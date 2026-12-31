//! What one line watches at its PBX: single extensions, and the lists of the PBX.

use std::collections::HashMap;
use std::sync::Arc;

use crate::sip::blf::Lamps;
use crate::sip::line::params::LineParams;
use crate::sip::lists::Lists;
use crate::sip::subscription::SubscriptionTask;
use crate::{LineId, PbxList};

/// One line's BLF subscriptions, keyed by watched extension.
pub(super) struct WatchedLine {
    params: Arc<LineParams>,
    tasks: HashMap<String, SubscriptionTask>,
    /// The lists of the PBX it follows, with the names they were asked for by.
    lists: HashMap<(PbxList, String), SubscriptionTask>,
}

impl WatchedLine {
    fn all(&self) -> impl Iterator<Item = &SubscriptionTask> {
        self.tasks.values().chain(self.lists.values())
    }

    pub fn into_tasks(self) -> impl Iterator<Item = SubscriptionTask> {
        self.tasks.into_values().chain(self.lists.into_values())
    }

    pub fn stop_all(&self) {
        self.all().for_each(SubscriptionTask::stop);
    }

    pub fn refresh_all(&self) {
        self.all().for_each(SubscriptionTask::refresh);
    }

    /// Makes the running subscriptions match `targets`: new ones start, removed ones end, unchanged
    /// ones keep running.
    pub fn watch(&mut self, targets: Vec<String>, lamps: &Lamps) {
        keep_only(&mut self.tasks, &targets);
        for target in targets {
            if !self.tasks.contains_key(&target) {
                let task = lamps.watch(&self.params, &target);
                self.tasks.insert(target, task);
            }
        }
    }

    /// The same for the lists.
    pub fn follow_lists(&mut self, wanted: Vec<(PbxList, String)>, follower: &Lists) {
        keep_only(&mut self.lists, &wanted);
        for (list, name) in wanted {
            if !self.lists.contains_key(&(list, name.clone())) {
                let task = follower.follow(&self.params, list, &name);
                self.lists.insert((list, name), task);
            }
        }
    }
}

/// Stops the subscriptions that are not `wanted` any more.
fn keep_only<K: Eq + std::hash::Hash>(tasks: &mut HashMap<K, SubscriptionTask>, wanted: &[K]) {
    tasks.retain(|key, task| {
        let keep = wanted.contains(key);
        if !keep {
            task.stop();
        }
        keep
    });
}

/// What `params` subscribes to. New line parameters (server, password) end everything that ran
/// with the old ones.
pub(super) fn watched_line(
    watched: &mut HashMap<LineId, WatchedLine>,
    params: LineParams,
) -> &mut WatchedLine {
    let line_id = params.line_id;
    if watched
        .get(&line_id)
        .is_some_and(|line| !line.params.same_as(&params))
        && let Some(old) = watched.remove(&line_id)
    {
        old.stop_all();
    }
    watched.entry(line_id).or_insert_with(|| WatchedLine {
        params: Arc::new(params),
        tasks: HashMap::new(),
        lists: HashMap::new(),
    })
}
