use jiff::civil::Date;
use rust_decimal::Decimal;

#[derive(Debug, PartialEq)]
pub struct Accounts([Account; 5]);

impl Accounts {
    pub fn new() -> Self {
        Self(["Assets", "Liabilities", "Equity", "Income", "Expenses"].map(Account::new))
    }

    pub fn roots(&self) -> impl Iterator<Item = &Account> {
        self.0.iter()
    }

    pub fn root_mut(&mut self, name: &str) -> Option<&mut Account> {
        self.0.iter_mut().find(|root| root.name == name)
    }

    pub fn find_account_mut(&mut self, path: &str) -> Option<&mut Account> {
        let mut parts = path.split('/');
        let mut current = self.root_mut(parts.next()?)?;
        for part in parts {
            current = current
                .children
                .iter_mut()
                .find(|child| child.name == part)?;
        }
        Some(current)
    }

    pub fn find_account(&self, path: &str) -> Option<&Account> {
        let mut parts = path.split('/');
        let root = parts.next()?;
        let mut current = self.roots().find(|account| account.name == root)?;
        for part in parts {
            current = current.children.iter().find(|child| child.name == part)?;
        }
        Some(current)
    }

    pub fn indented(&self) -> String {
        fn append(account: &Account, depth: usize, text: &mut String) {
            text.push_str(&"  ".repeat(depth));
            text.push_str(&account.name);
            text.push('\n');
            for child in &account.children {
                append(child, depth + 1, text);
            }
        }
        let mut text = String::new();
        for root in self.roots() {
            append(root, 0, &mut text);
        }
        text
    }
}

#[derive(Debug, PartialEq)]
pub struct Account {
    pub name: String,
    pub children: Vec<Account>,
}

impl Account {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            children: Vec::new(),
        }
    }
}

/// Match an account itself or a descendant, respecting path component boundaries.
pub fn account_in_subtree(account: &str, root: &str) -> bool {
    account == root
        || account
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with('/'))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Posting {
    pub account: String,
    pub amount: Decimal,
    pub inline_comment: Option<String>,
}

#[derive(Debug, PartialEq)]
pub struct Transaction {
    pub date: Date,
    pub description: String,
    pub postings: Vec<Posting>,
    pub comments: Vec<String>,
    pub inline_comment: Option<String>,
}

impl Transaction {
    pub fn new(date: Date, description: String, postings: Vec<Posting>) -> Self {
        Self {
            date,
            description,
            postings,
            comments: Vec::new(),
            inline_comment: None,
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct JournalMetadata {
    pub name: String,
    pub author: Option<String>,
    pub year: i32,
    pub currency: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RecurrenceFrequency {
    Daily,
    Weekly,
    Biweekly,
    Monthly,
}

impl std::fmt::Display for RecurrenceFrequency {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Daily => "daily",
            Self::Weekly => "weekly",
            Self::Biweekly => "biweekly",
            Self::Monthly => "monthly",
        })
    }
}

impl std::str::FromStr for RecurrenceFrequency {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "daily" => Ok(Self::Daily),
            "weekly" => Ok(Self::Weekly),
            "biweekly" => Ok(Self::Biweekly),
            "monthly" => Ok(Self::Monthly),
            _ => Err(format!(
                "unknown recurrence frequency `{value}`; expected daily, weekly, biweekly, or monthly"
            )),
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct RecurringTransaction {
    pub frequency: RecurrenceFrequency,
    pub start_date: Date,
    pub next_date: Date,
    pub description: String,
    pub postings: Vec<Posting>,
}

#[derive(Debug, PartialEq)]
pub struct AccountAlias {
    pub name: String,
    pub account: String,
}

#[derive(Debug, PartialEq)]
pub struct OptionalSections {
    pub aliases: bool,
    pub recurring: bool,
}

pub struct Journal {
    pub sections: OptionalSections,
    pub metadata: JournalMetadata,
    pub accounts: Accounts,
    pub aliases: Vec<AccountAlias>,
    pub transactions: Vec<Transaction>,
    pub recurring_transactions: Vec<RecurringTransaction>,
}
impl Journal {
    pub fn resolve_account<'a>(&'a self, reference: &'a str) -> &'a str {
        self.aliases
            .iter()
            .find(|alias| alias.name == reference)
            .map_or(reference, |alias| alias.account.as_str())
    }

    pub fn sort_transactions(&mut self) {
        self.transactions
            .sort_by_key(|transaction| transaction.date);
    }
}
