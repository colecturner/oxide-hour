//! The command bar's, the generals screen's and the chrome's tooltips, and
//! the label lookups (`TheGameText`) they use.

use super::*;

impl App {
    /// A CSF string, when the label has one.
    pub(super) fn csf(&self, label: &[u8]) -> Option<String> {
        if label.is_empty() {
            return None;
        }
        let (text, found) = self.text.as_ref()?.fetch(label);
        found.then(|| String::from_utf16_lossy(&text))
    }

    /// Whether the bar's contents changed since last frame, standing for
    /// `markUIDirty` (selection, rank, purchase points, the selected
    /// object's command set and group, its upgrade cameos, and the logic's
    /// own marks counted in `marks`), so `repopulateBuildTooltipLayout`
    /// runs.
    pub(super) fn tooltip_ui_dirty(
        last: &mut u64,
        marks: u32,
        selected: &[ObjectId],
        bar: Option<&controlbar::Bar>,
        generals: Option<&generals::Generals>,
    ) -> bool {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        marks.hash(&mut h);
        selected.hash(&mut h);
        // `onPlayerRankChanged`, `onPlayerSciencePurchasePointsChanged`.
        generals.map(|g| (g.rank, g.points)).hash(&mut h);
        if let Some(bar) = bar {
            bar.object.hash(&mut h);
            for b in &bar.buttons {
                (&b.label, b.enabled).hash(&mut h);
            }
            for g in &bar.group {
                g.count.hash(&mut h);
            }
            for c in bar.upgrade_cameos.iter().flatten() {
                c.1.hash(&mut h);
            }
        }
        let key = h.finish();
        std::mem::replace(last, key) != key
    }

    /// The build tooltip of the general's window under the cursor: a
    /// science button of the open purchase window or a special-power
    /// shortcut, with the window's `TOOLTIPDELAY`.
    pub(super) fn generals_tooltip(
        &self,
        generals: Option<&generals::Generals>,
        chrome: Option<&crate::chrome::Chrome>,
    ) -> Option<(controlbar::TipWindow, i32, controlbar::Tooltip)> {
        let g = generals?;
        let (window, tip) = match generals::hit(&self.generals.layout, self.cursor)? {
            generals::Hit::Science(rank, slot) => (
                controlbar::TipWindow::Science(rank, slot),
                g.purchase
                    .as_ref()?
                    .ranks
                    .get(rank)?
                    .get(slot)?
                    .as_ref()?
                    .tooltip
                    .clone()?,
            ),
            generals::Hit::Shortcut(i) => (
                controlbar::TipWindow::Shortcut(i),
                g.shortcuts.get(i)?.tooltip.clone()?,
            ),
            _ => return None,
        };
        let delay = chrome
            .and_then(|c| c.generals_tooltip_delay(window))
            .unwrap_or(-1);
        Some((window, delay, tip))
    }

    /// `populateBuildTooltipLayout` for the bar's own window under the
    /// cursor ([`controlbar::CHROME_TOOLTIPS`]): its command button's
    /// labels, or the generic window's, `PowerWindow`'s description
    /// formatted with the production and consumption.
    pub(super) fn chrome_tooltip(
        &self,
        chrome: &crate::chrome::Chrome,
        popup: &controlbar::HelpPopup,
        power: (i32, i32),
        sw: f32,
        sh: f32,
    ) -> Option<(&'static str, controlbar::Tooltip)> {
        let [cx, cy] = self.cursor;
        let (window, ..) = controlbar::CHROME_TOOLTIPS.iter().find(|(name, _)| {
            chrome
                .rect(name, sw, sh)
                .is_some_and(|[x, y, w, h]| cx >= x && cx < x + w && cy >= y && cy < y + h)
        })?;
        let (name, description) = popup.labels_of(window)?;
        let mut description = self.csf(description).unwrap_or_default();
        if *window == "PowerWindow" {
            description = power::description(&description, power);
        }
        Some((
            window,
            controlbar::Tooltip {
                name: self.csf(name).unwrap_or_default(),
                description,
                ..Default::default()
            },
        ))
    }

    /// `populateBuildTooltipLayout` for a button with a `TextLabel`.
    pub(super) fn tooltip(&self, b: &controlbar::Button) -> Option<controlbar::Tooltip> {
        let name = self.csf(&b.text_label)?;
        let cost = (b.cost > 0).then(|| {
            self.csf(b"TOOLTIP:Cost")
                .unwrap_or_else(|| "Cost: %d".into())
                .replacen("%d", &b.cost.to_string(), 1)
        });
        let mut description = self.csf(&b.description_label).unwrap_or_default();
        // `getRequiresList` of each prerequisite, joined with ", ", as
        // `CONTROLBAR:Requirements` ("Requires: %s") on a line of its own.
        let lists: Vec<String> = b
            .requires
            .iter()
            .map(|parts| {
                parts
                    .iter()
                    .map(|part| match part {
                        controlbar::Require::Name(label) => self
                            .csf(label)
                            .unwrap_or_else(|| String::from_utf8_lossy(label).into_owned()),
                        controlbar::Require::Or => format!(
                            " {} ",
                            self.csf(b"CONTROLBAR:OrRequirement")
                                .unwrap_or_else(|| "or".into())
                        ),
                        controlbar::Require::Break => "\n".into(),
                        controlbar::Require::Promotion => self
                            .csf(b"CONTROLBAR:GeneralsPromotion")
                            .unwrap_or_default(),
                    })
                    .collect()
            })
            .collect();
        if !lists.is_empty() {
            let requires = self
                .csf(b"CONTROLBAR:Requirements")
                .unwrap_or_else(|| "Requires: %s".into())
                .replacen("%s", &lists.join(", "), 1);
            if !description.is_empty() {
                description.push('\n');
            }
            description.push_str(&requires);
        }
        Some(controlbar::Tooltip {
            name,
            cost,
            description,
        })
    }
}
