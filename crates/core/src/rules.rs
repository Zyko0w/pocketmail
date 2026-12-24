//! Filtres automatiques (équivalent des « filtres de messages » de Thunderbird).

use regex::RegexBuilder;
use serde::{Deserialize, Serialize};

use crate::{Error, Result, model::Row};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Field {
    From,
    To,
    Subject,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    Contains,
    NotContains,
    Is,
    StartsWith,
    EndsWith,
    Regex,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Condition {
    pub field: Field,
    pub op: Op,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type", content = "value")]
pub enum Action {
    Move(String),
    Tag(String),
    MarkRead,
    Flag,
    Archive,
    Trash,
    Junk,
}

impl Action {
    /// Une action qui déplace le message rend les suivantes impossibles.
    pub fn relocates(&self) -> bool {
        matches!(
            self,
            Self::Move(_) | Self::Archive | Self::Trash | Self::Junk
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Rule {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    /// `None` : toutes les boîtes.
    pub account: Option<String>,
    /// Vrai : toutes les conditions ; faux : au moins une.
    pub all: bool,
    pub conditions: Vec<Condition>,
    pub actions: Vec<Action>,
}

fn matcher(pattern: &str) -> Result<regex::Regex> {
    RegexBuilder::new(pattern)
        .case_insensitive(true)
        .size_limit(1 << 20)
        .build()
        .map_err(|_| Error::invalid(format!("Expression régulière invalide : {pattern}")))
}

impl Condition {
    fn matches(&self, row: &Row) -> bool {
        let texts: Vec<String> = match self.field {
            Field::From => vec![format!("{} {}", row.from.name, row.from.email)],
            Field::To => row
                .to
                .iter()
                .chain(&row.cc)
                .map(|p| format!("{} {}", p.name, p.email))
                .collect(),
            Field::Subject => vec![row.subject.clone()],
        };
        if self.op == Op::Regex {
            return matcher(&self.value).is_ok_and(|re| texts.iter().any(|t| re.is_match(t)));
        }
        let needle = self.value.to_lowercase();
        let any = |f: &dyn Fn(&str) -> bool| texts.iter().any(|t| f(t.to_lowercase().trim()));
        match self.op {
            Op::Contains => any(&|t| t.contains(&needle)),
            Op::NotContains => !any(&|t| t.contains(&needle)),
            Op::StartsWith => any(&|t| t.starts_with(&needle)),
            Op::EndsWith => any(&|t| t.ends_with(&needle)),
            Op::Is => match self.field {
                // Une adresse se compare seule, sans le nom affiché que l'expéditeur choisit.
                Field::From => row.from.email.eq_ignore_ascii_case(&needle),
                Field::To => row
                    .to
                    .iter()
                    .chain(&row.cc)
                    .any(|p| p.email.eq_ignore_ascii_case(&needle)),
                Field::Subject => any(&|t| t == needle),
            },
            Op::Regex => false,
        }
    }
}

impl Rule {
    pub fn validate(&self) -> Result<()> {
        if self.conditions.is_empty() || self.actions.is_empty() {
            return Err(Error::invalid(
                "Une règle a besoin d'une condition et d'une action.",
            ));
        }
        for c in &self.conditions {
            // Une valeur vide correspondrait à tous les messages.
            if c.value.trim().is_empty() {
                return Err(Error::invalid("Remplissez la valeur de chaque condition."));
            }
            if c.op == Op::Regex {
                matcher(&c.value)?;
            }
        }
        Ok(())
    }

    pub fn matches(&self, row: &Row) -> bool {
        if !self.enabled
            || self.conditions.is_empty()
            || self.account.as_ref().is_some_and(|a| *a != row.account)
        {
            return false;
        }
        if self.all {
            self.conditions.iter().all(|c| c.matches(row))
        } else {
            self.conditions.iter().any(|c| c.matches(row))
        }
    }
}

/// Actions à appliquer à un message, dans l'ordre, arrêtées au premier déplacement.
pub fn evaluate(rules: &[Rule], row: &Row) -> Vec<Action> {
    let mut out: Vec<Action> = Vec::new();
    for rule in rules.iter().filter(|r| r.matches(row)) {
        for action in rule.actions.iter().filter(|a| !a.relocates()) {
            if !out.contains(action) {
                out.push(action.clone());
            }
        }
        // Le déplacement s'exécute en dernier : l'UID change ensuite.
        if let Some(action) = rule.actions.iter().find(|a| a.relocates()) {
            out.push(action.clone());
            break;
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::model::Person;

    pub fn row(from: &str, subject: &str) -> Row {
        Row {
            account: "a".into(),
            folder: "INBOX".into(),
            uid: 1,
            from: Person {
                name: "Expéditeur".into(),
                email: from.into(),
            },
            to: vec![],
            cc: vec![],
            subject: subject.into(),
            date: 0,
            size: 0,
            message_id: String::new(),
            references: vec![],
            has_attachments: false,
            is_list: false,
            seen: false,
            flagged: false,
            answered: false,
            draft: false,
            tags: vec![],
        }
    }

    fn rule(field: Field, op: Op, value: &str, actions: Vec<Action>) -> Rule {
        Rule {
            id: "r".into(),
            name: "r".into(),
            enabled: true,
            account: None,
            all: true,
            conditions: vec![Condition {
                field,
                op,
                value: value.into(),
            }],
            actions,
        }
    }

    #[test]
    fn contains_ignores_case() {
        let r = rule(Field::Subject, Op::Contains, "FACTURE", vec![Action::Flag]);
        assert!(r.matches(&row("a@b.c", "Votre facture de mai")));
    }

    #[test]
    fn is_on_sender_ignores_spoofed_display_name() {
        let r = rule(Field::From, Op::Is, "boss@corp.fr", vec![Action::Flag]);
        let mut spoof = row("evil@x.y", "");
        spoof.from.name = "boss@corp.fr".into();
        assert!(!r.matches(&spoof));
    }

    #[test]
    fn empty_value_is_refused() {
        assert!(
            rule(Field::From, Op::Contains, " ", vec![Action::Trash])
                .validate()
                .is_err()
        );
    }

    #[test]
    fn invalid_regex_is_refused() {
        assert!(
            rule(Field::From, Op::Regex, "(", vec![Action::Trash])
                .validate()
                .is_err()
        );
    }

    #[test]
    fn evaluation_stops_at_first_move_and_runs_it_last() {
        let rules = [
            rule(
                Field::Subject,
                Op::Contains,
                "x",
                vec![Action::Archive, Action::MarkRead],
            ),
            rule(Field::Subject, Op::Contains, "x", vec![Action::Trash]),
        ];
        assert_eq!(
            evaluate(&rules, &row("a@b.c", "x")),
            vec![Action::MarkRead, Action::Archive]
        );
    }
}
