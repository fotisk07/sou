use jiff::civil::Date;
use rust_decimal::Decimal;

#[derive(Debug, PartialEq)]
pub struct Accounts {
    assets: Account,
    liabilities: Account,
    equity: Account,
    income: Account,
    expenses: Account,
}
impl Accounts {
    pub fn new() -> Self {
        Self {
            assets: Account {
                name: "Assets".to_string(),
                children: vec![],
            },
            liabilities: Account {
                name: "Liabilities".to_string(),
                children: vec![],
            },
            equity: Account {
                name: "Equity".to_string(),
                children: vec![],
            },
            income: Account {
                name: "Income".to_string(),
                children: vec![],
            },
            expenses: Account {
                name: "Expenses".to_string(),
                children: vec![],
            },
        }
    }

    pub fn roots(&self) -> impl Iterator<Item = &Account> {
        [
            &self.assets,
            &self.liabilities,
            &self.equity,
            &self.income,
            &self.expenses,
        ]
        .into_iter()
    }

    pub fn root_mut(&mut self, name: &str) -> Option<&mut Account> {
        match name {
            "Assets" => Some(&mut self.assets),
            "Liabilities" => Some(&mut self.liabilities),
            "Equity" => Some(&mut self.equity),
            "Income" => Some(&mut self.income),
            "Expenses" => Some(&mut self.expenses),
            _ => None,
        }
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

    pub fn find_account(&self, name: &str) -> Option<&Account> {
        let mut parts = name.split('/');

        let account_type = parts.next()?;

        let mut current = match account_type {
            "Assets" => &self.assets,
            "Equity" => &self.equity,
            "Liabilities" => &self.liabilities,
            "Income" => &self.income,
            "Expenses" => &self.expenses,
            _ => return None,
        };

        for part in parts {
            current = current.children.iter().find(|child| child.name == part)?;
        }

        Some(current)
    }
}
#[derive(Debug, PartialEq)]
pub struct Account {
    pub name: String,
    pub children: Vec<Account>,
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
}

#[derive(Debug, PartialEq)]
pub struct Transaction {
    pub date: Date,
    pub description: String,
    pub postings: Vec<Posting>,
    pub cashflow: Vec<CashFlowOverride>,
}
impl Transaction {
    pub fn new(date: Date, description: String, postings: Vec<Posting>) -> Self {
        Self {
            date,
            description,
            postings,
            cashflow: Vec::new(),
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CashFlowRole {
    Cash,
    Opening,
    Operating,
    Savings,
    Investing,
    Financing,
}

impl std::fmt::Display for CashFlowRole {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Cash => "cash",
            Self::Opening => "opening",
            Self::Operating => "operating",
            Self::Savings => "savings",
            Self::Investing => "investing",
            Self::Financing => "financing",
        })
    }
}

impl std::str::FromStr for CashFlowRole {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "cash" => Ok(Self::Cash),
            "opening" => Ok(Self::Opening),
            "operating" => Ok(Self::Operating),
            "savings" => Ok(Self::Savings),
            "investing" => Ok(Self::Investing),
            "financing" => Ok(Self::Financing),
            _ => Err(format!(
                "unknown cash-flow role `{value}`; expected cash, opening, operating, savings, investing, or financing"
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CashFlowOverride {
    pub role: CashFlowRole,
    pub amount: Decimal,
}

impl std::str::FromStr for CashFlowOverride {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (role, amount) = value.split_once('=').ok_or("expected SECTION=AMOUNT")?;
        let role: CashFlowRole = role.trim().parse()?;
        if matches!(role, CashFlowRole::Cash | CashFlowRole::Opening) {
            return Err(
                "cash-flow overrides require operating, savings, investing, or financing".into(),
            );
        }
        let amount: Decimal = amount
            .trim()
            .parse()
            .map_err(|_| "invalid cash-flow amount")?;
        if amount.normalize().scale() > 2 {
            return Err("cash-flow amounts require at most two decimal places".into());
        }
        Ok(Self { role, amount })
    }
}

#[derive(Debug, PartialEq)]
pub struct CashFlowMapping {
    pub role: CashFlowRole,
    pub account: String,
}

#[derive(Debug, PartialEq)]
pub struct OptionalSections {
    pub aliases: bool,
    pub cashflow: bool,
    pub recurring: bool,
}

#[derive(Debug, PartialEq)]
pub struct Journal {
    pub sections: OptionalSections,
    pub metadata: JournalMetadata,
    pub accounts: Accounts,
    pub aliases: Vec<AccountAlias>,
    pub cashflow: Vec<CashFlowMapping>,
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

    pub fn cashflow_role(&self, account: &str) -> Option<CashFlowRole> {
        self.cashflow
            .iter()
            .find(|mapping| account_in_subtree(account, &mapping.account))
            .map(|mapping| mapping.role)
    }

    pub fn has_cash_mapping(&self) -> bool {
        self.cashflow
            .iter()
            .any(|mapping| mapping.role == CashFlowRole::Cash)
    }

    pub fn sort_transactions(&mut self) {
        self.transactions
            .sort_by_key(|transaction| transaction.date);
    }
}
