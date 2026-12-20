mod cli;
mod completion;
mod dates;
mod journal;
mod models;
mod output;
mod queries;
mod recurring;
mod validation;

use clap::{CommandFactory, Parser};
use cli::{Cli, Commands, RecurCommands};
use jiff::Zoned;
use models::{
    Account, Accounts, Journal, JournalMetadata, OptionalSections, Posting, RecurringTransaction,
    Transaction,
};
use validation::{
    validate_account_path, validate_metadata, validate_recurring, validate_transaction,
};

fn main() {
    clap_complete::CompleteEnv::with_factory(Cli::command).complete();
    match run(Cli::parse()) {
        Ok(Some(text)) => print!("{text}"),
        Ok(None) => {}
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}

fn run(cli: Cli) -> Result<Option<String>, String> {
    use Commands::*;
    let path = &cli.journal_path;
    if let Init {
        name,
        author,
        year,
        currency,
    } = cli.command
    {
        let metadata = JournalMetadata {
            name: name.trim().into(),
            author: author
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty()),
            year,
            currency,
        };
        validate_metadata(&metadata)?;
        let journal = Journal {
            sections: OptionalSections {
                aliases: true,
                cashflow: true,
                recurring: true,
            },
            metadata,
            accounts: Accounts::new(),
            aliases: Vec::new(),
            cashflow: Vec::new(),
            transactions: Vec::new(),
            recurring_transactions: Vec::new(),
        };
        journal::create_journal(path, &journal).map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                format!("{path} already exists")
            } else {
                format!("failed creating {path}: {error}")
            }
        })?;
        return Ok(Some(format!("Created {path}.\n")));
    }

    let mut journal = journal::load_journal(path)?;
    let year = journal.metadata.year;
    let today = Zoned::now().date();
    if matches!(cli.command, Recur { .. }) && !journal.sections.recurring {
        return Err("recurring commands require a [RECURRING] section; add an empty [RECURRING] section before [TRANSACTIONS] in your journal, then retry".into());
    }

    // Read-only commands return immediately. Successful mutations share one atomic save.
    let message = match cli.command {
        Init { .. } => unreachable!("handled before loading"),
        Check => return Ok(Some(format!("{path} is valid\n"))),
        List => return Ok(Some(journal.accounts.indented())),
        Pnl {
            period,
            report,
            depth,
        } => {
            let range = period.request().resolve(year, today)?;
            let columns = match report.breakdown() {
                Some(by) => queries::pnl_breakdown(&journal, range, by)?,
                None => vec![("Amount".into(), queries::pnl(&journal, range))],
            };
            return output::statement(&columns, &journal.metadata, depth, report.format);
        }
        Cf { period, report } => {
            let range = period.request().resolve(year, today)?;
            let columns = match report.breakdown() {
                Some(by) => queries::cf_breakdown(&journal, range, by)?,
                None => vec![("Amount".into(), queries::cf(&journal, range)?)],
            };
            return output::cf(&columns, &journal.metadata, report.format);
        }
        Bs {
            date,
            report,
            depth,
        } => {
            let request = date.request(None);
            let implicit_start = request.shortcut.is_none();
            let mut range = request.resolve(year, today)?;
            // Default comparisons start in January, not at the current month.
            if implicit_start {
                range.from = None;
            }
            let columns = match report.breakdown() {
                Some(by) => queries::bs_breakdown(&journal, range, by)?,
                None => vec![("Amount".into(), queries::bs(&journal, range))],
            };
            return output::statement(&columns, &journal.metadata, depth, report.format);
        }
        Ledger { account, period } => {
            let range = period.request().resolve(year, today)?;
            let account = journal.resolve_account(&account);
            let report = queries::ledger(&journal, account, range)
                .ok_or_else(|| format!("unknown account `{account}`"))?;
            return Ok(Some(output::format_ledger(account, &report, year)));
        }
        Sort => {
            journal.sort_transactions();
            Some("Journal sorted.\n".into())
        }
        Add { account } => {
            validate_account_path(&account).map_err(|error| format!("invalid account: {error}"))?;
            let (parent, name) = account
                .rsplit_once('/')
                .ok_or("specify a full account path, e.g. Assets/Bank")?;
            let parent = journal
                .accounts
                .find_account_mut(parent)
                .ok_or_else(|| format!("unknown parent account `{parent}`"))?;
            if parent.children.iter().any(|child| child.name == name) {
                return Err(format!("account `{account}` already exists"));
            }
            parent.children.push(Account::new(name));
            None
        }
        Recur { command } => match command {
            RecurCommands::List { details } => {
                return Ok(Some(output::format_recurring(
                    &journal.recurring_transactions,
                    details,
                )));
            }
            RecurCommands::Post { cutoff, dry_run } => {
                let through = cutoff
                    .request(Some(dates::PeriodShortcut::Today))
                    .resolve(year, today)?
                    .to
                    .ok_or("missing posting cutoff")?;
                let first = journal.transactions.len();
                recurring::post_due_transactions(&mut journal, through)?;
                let entries = &journal.transactions[first..];
                if entries.is_empty() {
                    return Ok(Some("No recurring transactions due.\n".into()));
                }
                let action = if dry_run { "Would post" } else { "Posted" };
                let count = entries.len();
                let plural = if count == 1 { "" } else { "s" };
                let mut text = format!("{action} {count} recurring transaction{plural}:\n");
                for entry in entries {
                    text.push_str(&format!("  {} {}\n", entry.date, entry.description));
                }
                if dry_run {
                    return Ok(Some(text));
                }
                Some(text)
            }
            RecurCommands::Add {
                description,
                postings,
                start,
                frequency,
            } => {
                let start_date = dates::resolve_start_date(year, start.as_deref(), today)?;
                let template = RecurringTransaction {
                    frequency: frequency.frequency(),
                    start_date,
                    next_date: start_date,
                    description,
                    postings: parse_split_postings(postings)?,
                };
                validate_recurring(&journal, &template)
                    .map_err(|error| format!("invalid recurring template: {error}"))?;
                journal.recurring_transactions.push(template);
                None
            }
        },
        Post {
            amount,
            from_account,
            to_account,
            description,
            options,
        } => {
            let posting = |account, amount| Posting {
                account: journal.resolve_account(account).into(),
                amount,
            };
            let postings = vec![
                posting(&from_account, -amount),
                posting(&to_account, amount),
            ];
            let date = dates::parse_date(year, &options.date)?;
            let mut entry = Transaction::new(date, description.join(" "), postings);
            entry.cashflow = options.cashflow;
            record(&mut journal, entry)?;
            None
        }
        Split {
            description,
            postings,
            options,
        } => {
            let date = dates::parse_date(year, &options.date)?;
            let mut entry = Transaction::new(date, description, parse_split_postings(postings)?);
            entry.cashflow = options.cashflow;
            record(&mut journal, entry)?;
            None
        }
    };
    journal::write_journal(path, &journal)?;
    Ok(message)
}

fn record(journal: &mut Journal, transaction: Transaction) -> Result<(), String> {
    validate_transaction(journal, &transaction)
        .map_err(|error| format!("invalid transaction: {error}"))?;
    journal.transactions.push(transaction);
    Ok(())
}

fn parse_split_postings(values: Vec<String>) -> Result<Vec<Posting>, String> {
    if !values.len().is_multiple_of(2) {
        return Err("each account must be followed by an amount".into());
    }
    let mut values = values.into_iter();
    let mut postings = Vec::new();
    while let (Some(account), Some(value)) = (values.next(), values.next()) {
        let amount = value
            .parse()
            .map_err(|_| format!("invalid amount `{value}` for account `{account}`"))?;
        postings.push(Posting { account, amount });
    }
    Ok(postings)
}
