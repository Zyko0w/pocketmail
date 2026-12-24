//! Cache en mémoire, borné, jamais écrit sur le disque.
//!
//! Deux niveaux : les lignes de liste par dossier, et les messages ouverts, évincés selon leur
//! poids réel. La relecture d'un mail ou un retour de dossier est donc instantanée sans que la
//! consommation dépende de la taille de la boîte.

use std::{
    collections::{HashMap, VecDeque},
    hash::Hash,
    sync::Arc,
};

use crate::model::{Row, Source};

/// LRU pondéré en octets.
pub struct Weighted<K, V> {
    map: HashMap<K, (V, usize)>,
    order: VecDeque<K>,
    used: usize,
    max: usize,
}

impl<K: Hash + Eq + Clone, V: Clone> Weighted<K, V> {
    pub fn new(max: usize) -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
            used: 0,
            max,
        }
    }

    pub fn get(&mut self, k: &K) -> Option<V> {
        let v = self.map.get(k)?.0.clone();
        self.touch(k);
        Some(v)
    }

    // Linéaire, mais sur quelques centaines d'entrées au plus.
    fn touch(&mut self, k: &K) {
        if let Some(i) = self.order.iter().position(|x| x == k)
            && let Some(k) = self.order.remove(i)
        {
            self.order.push_back(k);
        }
    }

    pub fn insert(&mut self, k: K, v: V, weight: usize) {
        self.remove(&k);
        // Un élément qui viderait la moitié du cache n'y entre pas.
        if weight > self.max / 2 {
            return;
        }
        self.used += weight;
        self.map.insert(k.clone(), (v, weight));
        self.order.push_back(k);
        while self.used > self.max {
            let Some(old) = self.order.front().cloned() else {
                break;
            };
            self.remove(&old);
        }
    }

    pub fn remove(&mut self, k: &K) {
        if let Some((_, w)) = self.map.remove(k) {
            self.used -= w;
            self.order.retain(|x| x != k);
        }
    }

    pub fn retain(&mut self, keep: impl Fn(&K) -> bool) {
        let gone: Vec<K> = self.map.keys().filter(|k| !keep(k)).cloned().collect();
        for k in gone {
            self.remove(&k);
        }
    }

    pub fn used(&self) -> usize {
        self.used
    }
}

/// État connu d'un dossier.
#[derive(Default)]
pub struct FolderState {
    pub validity: u32,
    pub uid_next: u32,
    pub exists: u32,
    pub rows: HashMap<u32, Row>,
    /// Résultats de recherche (critère → UID décroissants).
    pub searches: HashMap<String, Arc<Vec<u32>>>,
}

const MAX_ROWS: usize = 20_000;

#[derive(Default)]
pub struct Folders {
    map: HashMap<Source, FolderState>,
    order: VecDeque<Source>,
}

impl Folders {
    /// Accès au dossier, qui devient le plus récent ; évince les plus anciens si besoin.
    pub fn entry(&mut self, key: &Source) -> &mut FolderState {
        self.order.retain(|k| k != key);
        self.order.push_back(key.clone());
        let mut total: usize = self.map.values().map(|f| f.rows.len()).sum();
        while total > MAX_ROWS && self.order.len() > 1 {
            let Some(old) = self.order.pop_front() else {
                break;
            };
            total -= self.map.remove(&old).map_or(0, |f| f.rows.len());
        }
        self.map.entry(key.clone()).or_default()
    }

    pub fn peek(&mut self, key: &Source) -> Option<&mut FolderState> {
        self.map.get_mut(key)
    }

    pub fn forget_account(&mut self, account: &str) {
        self.map.retain(|k, _| k.account != account);
        self.order.retain(|k| k.account != account);
    }

    pub fn rows(&self) -> impl Iterator<Item = &Row> {
        self.map.values().flat_map(|f| f.rows.values())
    }
}

impl FolderState {
    /// Aligne l'état sur ce qu'annonce le serveur au `SELECT`.
    pub fn sync(&mut self, validity: u32, uid_next: u32, exists: u32) {
        if self.validity != validity {
            *self = Self {
                validity,
                ..Self::default()
            };
        }
        if self.uid_next != uid_next || self.exists != exists {
            self.searches.clear();
        }
        self.uid_next = uid_next;
        self.exists = exists;
    }

    pub fn remove(&mut self, uids: &[u32]) {
        for u in uids {
            self.rows.remove(u);
        }
        self.searches.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn least_recently_used_goes_first() {
        let mut c = Weighted::new(100);
        c.insert(1, 'a', 40);
        c.insert(2, 'b', 40);
        c.get(&1);
        c.insert(3, 'c', 40);
        assert_eq!(
            (c.get(&1), c.get(&2), c.get(&3)),
            (Some('a'), None, Some('c'))
        );
        assert_eq!(c.used(), 80);
    }

    #[test]
    fn oversized_value_is_not_cached() {
        let mut c = Weighted::new(100);
        c.insert(1, 'a', 10);
        c.insert(2, 'b', 90);
        assert_eq!((c.get(&1), c.get(&2)), (Some('a'), None));
    }

    #[test]
    fn new_uidvalidity_drops_everything() {
        let mut f = FolderState::default();
        f.sync(1, 5, 4);
        f.rows.insert(1, crate::rules::tests::row("a@b.c", "x"));
        f.sync(2, 5, 4);
        assert!(f.rows.is_empty());
    }
}
