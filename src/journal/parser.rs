use crate::models::{
    Account, AccountAlias, Accounts, Journal, JournalMetadata, OptionalSections, Posting,
    RecurringTransaction, Transaction,
};
use crate::validation::{valid_label, validate_currency};
use std::{collections::HashSet, fmt::Display};

// A borrowed slice carries its original line number through section and line splits.
#[derive(Clone, Copy, Default)]
struct Source<'a> {
    text: &'a str,
    line: usize,
}

impl<'a> Source<'a> {
    fn error(self, message: impl Display) -> String {
        format!("parse error (line {}): {message}", self.line)
    }

    fn split(self, header: &str) -> (Self, Option<Self>) {
        let Some((before, after)) = self.text.split_once(header) else {
            return (self, None);
        };
        let line = self.line + before.bytes().filter(|&b| b == b'\n').count();
        (
            Self {
                text: before,
                ..self
            },
            Some(Self { text: after, line }),
        )
    }

    fn required(self, header: &str) -> Result<(Self, Self), String> {
        let (before, after) = self.split(header);
        let after = after.ok_or_else(|| format!("parse error: missing {header} section"))?;
        Ok((before, after))
    }

    fn lines(self) -> impl Iterator<Item = Self> {
        self.text
            .lines()
            .enumerate()
            .filter(|(_, text)| !text.trim().is_empty())
            .map(move |(offset, text)| Self {
                text,
                line: self.line + offset,
            })
    }

    fn pair(self, delimiter: char, expected: &str) -> Result<(&'a str, &'a str), String> {
        self.text
            .split_once(delimiter)
            .map(|(key, value)| (key.trim(), value.trim()))
            .ok_or_else(|| self.error(format!("expected {expected}")))
    }

    fn posting(self, inline_comment: Option<String>) -> Result<Posting, String> {
        let mut parts = self.text.split_whitespace();
        let account = parts
            .next()
            .ok_or_else(|| self.error("missing posting account"))?;
        let amount = parts
            .next()
            .ok_or_else(|| self.error("missing posting amount"))?;
        if parts.next().is_some() {
            return Err(self.error("unexpected text after posting amount"));
        }
        Ok(Posting {
            account: account.into(),
            amount: amount
                .parse()
                .map_err(|_| self.error(format!("invalid amount `{amount}`")))?,
            inline_comment,
        })
    }
}

pub fn parse_journal(text: &str) -> Result<Journal, String> {
    let (prefix, transactions) = Source { text, line: 1 }.required("[TRANSACTIONS]")?;
    if let Some(line) = prefix.lines().find(|line| line.text.contains('#')) {
        return Err(line.error("comments are only allowed in [TRANSACTIONS]"));
    }
    let (header, body) = prefix.required("[ACCOUNTS]")?;
    let (_, metadata) = header.required("[JOURNAL]")?;
    let (body, recurring) = body.split("[RECURRING]");
    let (accounts, aliases) = body.split("[ALIASES]");
    let sections = OptionalSections {
        aliases: aliases.is_some(),
        recurring: recurring.is_some(),
    };
    Ok(Journal {
        sections,
        accounts: parse_accounts(accounts)?,
        aliases: parse_aliases(aliases.unwrap_or_default())?,
        transactions: parse_transactions(transactions)?,
        recurring_transactions: parse_recurring(recurring.unwrap_or_default())?,
        metadata: parse_metadata(metadata)?,
    })
}

fn parse_accounts(section: Source) -> Result<Accounts, String> {
    let mut accounts = Accounts::new();
    let mut stack = Vec::new();
    let mut declared = HashSet::new();
    for line in section.lines() {
        let indent = line.text.len() - line.text.trim_start().len();
        if !indent.is_multiple_of(2) || !line.text[..indent].bytes().all(|b| b == b' ') {
            return Err(line.error("account indentation must use two spaces per level"));
        }
        let depth = indent / 2;
        if depth > stack.len() {
            return Err(line.error("account is missing a parent"));
        }
        let name = line.text.trim();
        stack.truncate(depth);
        stack.push(name);
        if !declared.insert(stack.join("/")) {
            return Err(line.error(format!("duplicate account `{}`", stack.join("/"))));
        }
        let mut parent = accounts
            .root_mut(stack[0])
            .ok_or_else(|| line.error(format!("unknown root account `{name}`")))?;
        // Indentation always descends through the most recently declared child.
        for _ in 1..depth {
            parent = parent
                .children
                .last_mut()
                .expect("parent depth checked above");
        }
        if depth > 0 {
            parent.children.push(Account::new(name));
        }
    }
    Ok(accounts)
}

fn parse_aliases(section: Source) -> Result<Vec<AccountAlias>, String> {
    let mut aliases = Vec::new();
    for line in section.lines() {
        let (name, account) = line.pair('=', "ALIAS = ACCOUNT")?;
        aliases.push(AccountAlias {
            name: name.into(),
            account: account.into(),
        });
    }
    Ok(aliases)
}

fn parse_transactions(section: Source) -> Result<Vec<Transaction>, String> {
    let mut lines = section.lines().peekable();
    let mut transactions: Vec<Transaction> = Vec::new();
    let mut comments = Vec::new();
    while let Some(mut line) = lines.next() {
        let inline_comment = match line.text.split_once('#') {
            Some((text, comment)) if text.trim().is_empty() => {
                if line.line == section.line || lines.peek().is_none() {
                    return Err(line.error(
                        "standalone comments must precede a transaction on their own line",
                    ));
                }
                comments.push(comment.trim().into());
                continue;
            }
            Some((text, comment)) => {
                line.text = text.trim_end();
                Some(comment.trim().into())
            }
            None => None,
        };
        if line.text.starts_with(' ') {
            if !comments.is_empty() {
                return Err(line.error("standalone comments cannot interrupt postings"));
            }
            let entry = transactions
                .last_mut()
                .ok_or_else(|| line.error("posting without a transaction"))?;
            entry.postings.push(line.posting(inline_comment)?);
            continue;
        }
        let (date, description) = line
            .text
            .split_once(char::is_whitespace)
            .ok_or_else(|| line.error("expected DATE DESCRIPTION"))?;
        transactions.push(Transaction {
            date: date
                .parse()
                .map_err(|_| line.error(format!("invalid date `{date}`")))?,
            description: description.into(),
            postings: Vec::new(),
            comments: std::mem::take(&mut comments),
            inline_comment,
        });
    }
    Ok(transactions)
}

fn parse_recurring(section: Source) -> Result<Vec<RecurringTransaction>, String> {
    let mut lines = section.lines().peekable();
    let mut templates = Vec::new();
    while let Some(header) = lines.next() {
        let expected = || header.error("expected FREQUENCY DATE DESCRIPTION");
        let (frequency, rest) = header
            .text
            .split_once(char::is_whitespace)
            .ok_or_else(expected)?;
        let frequency = frequency.parse().map_err(|e: String| header.error(e))?;
        let (start, description) = rest
            .trim_start()
            .split_once(char::is_whitespace)
            .ok_or_else(expected)?;
        let start_date = start
            .parse()
            .map_err(|_| header.error(format!("invalid recurring start date `{start}`")))?;
        let mut next_date = None;
        let mut postings = Vec::new();
        while let Some(line) = lines.next_if(|line| line.text.starts_with(' ')) {
            if let Some(value) = line.text.trim().strip_prefix("next:") {
                if next_date.is_some() {
                    return Err(line.error("duplicate recurring next date"));
                }
                next_date = Some(
                    value
                        .trim()
                        .parse()
                        .map_err(|_| line.error("invalid recurring next date"))?,
                );
            } else {
                postings.push(line.posting(None)?);
            }
        }
        templates.push(RecurringTransaction {
            frequency,
            start_date,
            next_date: next_date.ok_or_else(|| header.error("missing recurring next date"))?,
            description: description.into(),
            postings,
        });
    }
    Ok(templates)
}

fn parse_metadata(section: Source) -> Result<JournalMetadata, String> {
    let (mut name, mut author, mut year, mut currency) = (None, None, None, None);
    let mut seen = HashSet::new();
    for line in section.lines() {
        let (key, value) = line.pair(':', "metadata KEY: VALUE")?;
        if !seen.insert(key) {
            return Err(line.error("Duplicate key metadata"));
        }
        match key {
            "name" if value.is_empty() => return Err(line.error("No values")),
            "name" => name = Some(value.into()),
            "author" if !valid_label(value) => {
                return Err(line.error("author must contain no control characters or brackets"));
            }
            "author" => author = Some(value),
            "year" => {
                let parsed = value
                    .parse()
                    .map_err(|_| line.error("year must be an integer"))?;
                if !(1..=9999).contains(&parsed) {
                    return Err(line.error("year must be between 1 and 9999"));
                }
                year = Some(parsed);
            }
            "currency" => {
                validate_currency(value).map_err(|e| line.error(e))?;
                currency = Some(value.into());
            }
            _ => return Err(line.error(format!("unknown metadata field `{key}`"))),
        }
    }
    let missing = |key| format!("parse error: missing metadata field `{key}`");
    let author = author
        .ok_or_else(|| format!("{}; add `author:` (a name is optional)", missing("author")))?;
    Ok(JournalMetadata {
        name: name.ok_or_else(|| missing("name"))?,
        author: (!author.is_empty()).then(|| author.into()),
        year: year.ok_or_else(|| missing("year"))?,
        currency: currency.ok_or_else(|| missing("currency"))?,
    })
}
