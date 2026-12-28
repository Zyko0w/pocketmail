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
    Cc,
    /// Texte du message : oblige à le télécharger.
    Body,
    /// Taille en Ko.
    Size,
    /// « oui » ou « non ».
    Attachment,
    /// Liste de diffusion : « oui » ou « non ».
    List,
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
    Above,
    Below,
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
    /// Transfère à cette adresse.
    Forward(String),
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
    /// Les règles suivantes sont ignorées pour ce message.
    #[serde(default)]
    pub stop: bool,
}

fn matcher(pattern: &str) -> Result<regex::Regex> {
    RegexBuilder::new(pattern)
        .case_insensitive(true)
        .size_limit(1 << 20)
        .build()
        .map_err(|_| Error::invalid(format!("Expression régulière invalide : {pattern}")))
}

fn yes(v: &str) -> bool {
    !v.trim().eq_ignore_ascii_case("non")
}

impl Condition {
    fn matches(&self, row: &Row, body: &str) -> bool {
        match self.field {
            Field::Size => {
                let Ok(limit) = self.value.trim().parse::<u64>() else {
                    return false;
                };
                let size = u64::from(row.size) / 1024;
                return if self.op == Op::Below {
                    size < limit
                } else {
                    size > limit
                };
            }
            Field::Attachment => return row.has_attachments == yes(&self.value),
            Field::List => return row.is_list == yes(&self.value),
            _ => {}
        }
        let texts: Vec<String> = match self.field {
            Field::From => vec![format!("{} {}", row.from.name, row.from.email)],
            Field::To => row
                .to
                .iter()
                .chain(&row.cc)
                .map(|p| format!("{} {}", p.name, p.email))
                .collect(),
            Field::Subject => vec![row.subject.clone()],
            Field::Cc => row
                .cc
                .iter()
                .map(|p| format!("{} {}", p.name, p.email))
                .collect(),
            Field::Body => vec![body.to_string()],
            Field::Size | Field::Attachment | Field::List => vec![],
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
                Field::Cc => row.cc.iter().any(|p| p.email.eq_ignore_ascii_case(&needle)),
                _ => any(&|t| t == needle),
            },
            Op::Regex | Op::Above | Op::Below => false,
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
            if c.field == Field::Size && c.value.trim().parse::<u64>().is_err() {
                return Err(Error::invalid("La taille est un nombre de Ko."));
            }
        }
        for a in &self.actions {
            if let Action::Forward(to) = a
                && to.trim().parse::<lettre::Address>().is_err()
            {
                return Err(Error::invalid(format!(
                    "Adresse de transfert invalide : « {to} »."
                )));
            }
        }
        Ok(())
    }

    pub fn needs_body(&self) -> bool {
        self.enabled && self.conditions.iter().any(|c| c.field == Field::Body)
    }

    pub fn matches(&self, row: &Row, body: &str) -> bool {
        if !self.enabled
            || self.conditions.is_empty()
            || self.account.as_ref().is_some_and(|a| *a != row.account)
        {
            return false;
        }
        if self.all {
            self.conditions.iter().all(|c| c.matches(row, body))
        } else {
            self.conditions.iter().any(|c| c.matches(row, body))
        }
    }
}

/// Actions à appliquer à un message, dans l'ordre, arrêtées au premier déplacement.
pub fn evaluate(rules: &[Rule], row: &Row, body: &str) -> Vec<Action> {
    let mut out: Vec<Action> = Vec::new();
    for rule in rules.iter().filter(|r| r.matches(row, body)) {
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
        if rule.stop {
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
            receipt_sent: false,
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
            stop: false,
        }
    }

    #[test]
    fn body_size_and_attachment_conditions() {
        let mut m = row("a@b.c", "x");
        m.size = 3 << 20;
        let hit =
            |f, op, v: &str| rule(f, op, v, vec![Action::Flag]).matches(&m, "Votre code : 42");
        assert!(hit(Field::Body, Op::Contains, "code"));
        assert!(hit(Field::Size, Op::Above, "2048") && !hit(Field::Size, Op::Below, "2048"));
        assert!(hit(Field::Attachment, Op::Is, "non") && !hit(Field::List, Op::Is, "oui"));
    }

    #[test]
    fn stop_shields_from_later_rules() {
        let mut first = rule(Field::Subject, Op::Contains, "x", vec![Action::Flag]);
        first.stop = true;
        let rules = [
            first,
            rule(Field::Subject, Op::Contains, "x", vec![Action::Trash]),
        ];
        assert_eq!(evaluate(&rules, &row("a@b.c", "x"), ""), vec![Action::Flag]);
    }

    #[test]
    fn bad_forward_address_is_refused() {
        let r = rule(
            Field::Subject,
            Op::Contains,
            "x",
            vec![Action::Forward("nul".into())],
        );
        assert!(r.validate().is_err());
    }

    #[test]
    fn contains_ignores_case() {
        let r = rule(Field::Subject, Op::Contains, "FACTURE", vec![Action::Flag]);
        assert!(r.matches(&row("a@b.c", "Votre facture de mai"), ""));
    }

    #[test]
    fn is_on_sender_ignores_spoofed_display_name() {
        let r = rule(Field::From, Op::Is, "boss@corp.fr", vec![Action::Flag]);
        let mut spoof = row("evil@x.y", "");
        spoof.from.name = "boss@corp.fr".into();
        assert!(!r.matches(&spoof, ""));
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
            evaluate(&rules, &row("a@b.c", "x"), ""),
            vec![Action::MarkRead, Action::Archive]
        );
    }
}
