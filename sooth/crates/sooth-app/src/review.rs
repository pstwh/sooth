use std::time::{Duration, Instant};

use sooth_vault::proposals;

use crate::app::App;
use crate::i18n::{t, tf};
use crate::plugins::{PROPOSALS, PendingProposal};
use crate::workspace::TabKind;

const CHECK_EVERY: Duration = Duration::from_millis(600);

#[derive(Default)]
pub struct ReviewState {
    stamp: u64,
    checked: Option<Instant>,
    known: Vec<String>,
    pub showing_current: Vec<String>,
}

impl App {
    pub fn pending_proposals(&self) -> Vec<PendingProposal> {
        PROPOSALS.read().map(|list| list.clone()).unwrap_or_default()
    }

    pub fn poll_proposals(&mut self, force: bool) {
        if !force && self.review.checked.is_some_and(|t| t.elapsed() < CHECK_EVERY) {
            return;
        }
        self.review.checked = Some(Instant::now());
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else {
            if let Ok(mut list) = PROPOSALS.write() {
                list.clear();
            }
            return;
        };
        let stamp = proposals::stamp(&root);
        if !force && stamp == self.review.stamp {
            return;
        }
        self.review.stamp = stamp;
        let pending: Vec<PendingProposal> = proposals::list(&root)
            .into_iter()
            .map(|proposal| {
                let current = std::fs::read_to_string(root.join(&proposal.path)).ok();
                let stale = current != proposal.base;
                PendingProposal { proposal, stale }
            })
            .collect();
        let fresh: Vec<(String, String)> = pending
            .iter()
            .filter(|p| !self.review.known.contains(&p.proposal.id))
            .map(|p| (p.proposal.path.clone(), p.proposal.summary.clone()))
            .collect();
        self.review.known = pending.iter().map(|p| p.proposal.id.clone()).collect();
        if let Ok(mut list) = PROPOSALS.write() {
            *list = pending;
        }
        for (path, summary) in fresh {
            let name = sooth_vault::stem_of(&path).to_string();
            self.notify(tf(
                "review.assistant_suggested",
                &[("name", &name), ("summary", &summary)],
            ));
        }
    }

    pub fn approve_proposal(&mut self, id: &str) {
        let Some(pending) = self.pending_proposals().into_iter().find(|p| p.proposal.id == id) else {
            return;
        };
        let path = pending.proposal.path.clone();
        let content = pending.proposal.content.clone();
        let mut applied = false;
        for index in 0..self.tabs.len() {
            if let TabKind::Note(note) = &mut self.tabs[index].kind
                && note.path == path
            {
                note.text = content.clone();
                applied = true;
            }
        }
        if applied {
            self.save_all();
        } else if let Some(vault) = self.vault.as_mut() {
            if let Some(parent) = std::path::Path::new(&path).parent() {
                let _ = vault.ensure_folder(&parent.to_string_lossy());
            }
            if let Err(err) = vault.write_text(&path, &content) {
                self.error(tf("review.apply_failed", &[("error", &err)]));
                return;
            }
        }
        self.finish_proposal(id);
        self.notify(t("review.applied"));
    }

    pub fn reject_proposal(&mut self, id: &str) {
        self.finish_proposal(id);
        self.notify(t("review.discarded"));
    }

    pub fn finish_proposal(&mut self, id: &str) {
        if let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) {
            proposals::remove(&root, id);
        }
        self.review.showing_current.retain(|p| p != id);
        self.poll_proposals(true);
    }
}
