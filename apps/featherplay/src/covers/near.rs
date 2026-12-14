//! A model of cards whose covers come as they near the view and go once far from it
//! (`NearCards`): Home's shelves and Library's grids. Their pages had every card's cover
//! decoded as the list arrived and kept them all in the cards, past the in-memory cache's cap.

use std::ops::RangeInclusive;
use std::rc::Rc;

use slint::{Model, VecModel};

use super::Covers;
use crate::ui::{CardItem, PageKind};

/// The cards of one model, their covers' URLs by row, and which were asked for.
pub struct NearCards {
    page: PageKind,
    model: Rc<VecModel<CardItem>>,
    urls: Vec<Option<String>>,
    asked: Vec<bool>,
    /// The covers' size, logical pixels.
    size: (u32, u32),
}

impl NearCards {
    /// `model`'s cards held by `page`, `urls[i]` for row `i`, their covers `width`×`height`.
    /// Nothing is asked for yet.
    pub fn new(
        page: PageKind,
        model: Rc<VecModel<CardItem>>,
        urls: Vec<Option<String>>,
        (width, height): (u32, u32),
    ) -> NearCards {
        let asked = vec![false; urls.len()];
        NearCards {
            page,
            model,
            urls,
            asked,
            size: (width, height),
        }
    }

    pub fn model(&self) -> &Rc<VecModel<CardItem>> {
        &self.model
    }

    /// The list changed in place (`urls` by row now): a card that shows its cover keeps it,
    /// the rest are asked for as they come near.
    pub fn renew(&mut self, urls: Vec<Option<String>>) {
        self.asked = (0..urls.len())
            .map(|i| {
                self.model
                    .row_data(i)
                    .is_some_and(|r| r.cover.size().width > 0)
            })
            .collect();
        self.urls = urls;
    }

    /// Cards `near` came near the view: their covers not asked for yet are.
    pub fn ask(&mut self, covers: &Covers, near: RangeInclusive<usize>) {
        let end = (*near.end()).min(self.urls.len().saturating_sub(1));
        let mut items = Vec::new();
        for i in *near.start()..=end {
            if i < self.urls.len()
                && !std::mem::replace(&mut self.asked[i], true)
                && let Some(url) = &self.urls[i]
            {
                items.push((i, url.clone()));
            }
        }
        if !items.is_empty() {
            let (w, h) = self.size;
            covers.cards_indices_sized(self.page, &self.model, items, w, h);
        }
    }

    /// The cards outside `keep` let their covers go (asked for again as they come near).
    pub fn keep(&mut self, covers: &Covers, keep: RangeInclusive<usize>) {
        let far: Vec<usize> = (0..self.asked.len())
            .filter(|i| self.asked[*i] && !keep.contains(i))
            .collect();
        if far.is_empty() {
            return;
        }
        for &i in &far {
            self.asked[i] = false;
        }
        covers.forget_cards(&self.model, far);
    }

    /// Every card lets its cover go.
    pub fn let_go(&mut self, covers: &Covers) {
        let all = 0..self.asked.len();
        let asked: Vec<usize> = all.filter(|i| self.asked[*i]).collect();
        if asked.is_empty() {
            return;
        }
        self.asked.fill(false);
        covers.forget_cards(&self.model, asked);
    }
}
