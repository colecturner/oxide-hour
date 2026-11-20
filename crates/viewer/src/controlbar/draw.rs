//! Drawing the bar: the buttons with their overlays, the production queue
//! and its progress bars, and the money counter.

use super::*;

/// `W3DGadgetProgressBarDraw` with `OCLTimerProgressBar`'s colours: the
/// back's border and fill, then, past nothing, the bar's border and fill
/// `progress` percent across, lit along its top and left edges.
pub fn draw_progress_bar(frame: &mut HudFrame, rect: [f32; 4], progress: i32) {
    let rgb = |r: u8, g: u8, b: u8| [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0];
    let [x, y, w, h] = rect.map(|v| v.trunc());
    frame.frame(x, y, w, h, 1.0, rgb(63, 61, 59));
    frame.rect(x + 1.0, y + 1.0, w - 2.0, h - 2.0, rgb(2, 2, 2));
    if progress == 0 {
        return;
    }
    // `(size.x * progress) / 100` in integers.
    let across = ((w as i32 * progress) / 100) as f32;
    if across > 1.0 {
        frame.frame(x, y, across, h, 1.0, rgb(61, 59, 57));
    }
    let fill = across - 2.0;
    if fill > 1.0 {
        frame.rect(x + 1.0, y + 1.0, fill, h - 2.0, rgb(138, 140, 140));
        frame.line(
            [x + 1.0, y + 1.0],
            [x + 1.0 + fill, y + 1.0],
            1.0,
            rgb(255, 255, 255),
        );
        frame.line(
            [x + 1.0, y + 1.0],
            [x + 1.0, y + h - 1.0],
            1.0,
            rgb(200, 200, 200),
        );
    }
}

/// The bar's buttons and queue as the windows draw them
/// (`W3DGadgetPushButtonImageDraw`): the image over the window, greyed
/// while disabled, the build-up clock over what is left to charge, and
/// the border of the button's `ButtonBorderType` a pixel outside it, then
/// the overlay states (`WIN_STATUS_USE_OVERLAY_STATES`) of the button
/// `hover` is on and the one held down (`pressed`).
pub fn draw_in(
    frame: &mut HudFrame,
    bar: &Bar,
    layout: &Layout,
    chrome: &Chrome,
    hover: Option<Hit>,
    pressed: Option<usize>,
) {
    for (i, (button, r)) in bar.buttons.iter().zip(&layout.buttons).enumerate() {
        let [bx, by, bw, bh] = *r;
        if bw <= 0.0 {
            continue;
        }
        // `W3DGadgetPushButtonImageDrawOne` with overlay states: a
        // disabled button in grey, but in colour while not ready (under its
        // clock) and at 144/255 when it can't be afforded
        // (`WIN_STATUS_ALWAYS_COLOR`).
        let grey = !button.enabled
            && !matches!(
                button.availability,
                Availability::NotReady(_) | Availability::CantAfford
            );
        let tint = if !button.enabled && button.availability == Availability::CantAfford {
            [144.0 / 255.0, 144.0 / 255.0, 144.0 / 255.0, 1.0]
        } else {
            [1.0; 4]
        };
        let image = if button.empty_exit {
            chrome.slot_exit.as_ref().or(button.image.as_ref())
        } else {
            button.image.as_ref()
        };
        match image {
            Some(image) if grey => frame.image_grayscale(image, bx, by, bw, bh),
            Some(image) => frame.image(image, bx, by, bw, bh, tint),
            // `setControlCommand` sets no text on a command button (its
            // label becomes the tooltip) and an image only from
            // `ButtonImage`: one without shows only its border.
            None => {}
        }
        // `W3DGadgetPushButtonImageDraw`: the overlay over the button,
        // then the clock.
        if let Some(overlay) = &button.overlay {
            frame.image(overlay, bx, by, bw, bh, [1.0; 4]);
        }
        if let Availability::NotReady(done) = button.availability {
            // `drawRemainingRectClock` in `BuildUpClockColor`.
            let percent = (done * 100.0) as i32;
            frame.remaining_rect_clock(*r, percent, [0.0, 0.0, 0.0, 160.0 / 255.0]);
        }
        if let Some(c) = chrome.button_border(button.border) {
            frame.frame(bx - 1.0, by - 1.0, bw + 2.0, bh + 2.0, 1.0, c);
        }
        // The overlay states of an enabled button: hilited and selected
        // (held down), `Cameo_push`; hilited, `Cameo_hilited`; selected
        // only, `Cameo_push` (a `CHECK_LIKE` button that is on:
        // `COMMAND_ACTIVE` sets its visual check).
        let hilited = hover == Some(Hit::Button(i));
        let selected = pressed == Some(i) || button.availability == Availability::Active;
        overlay_states(frame, chrome, *r, button.enabled, hilited, selected);
    }
}

/// `W3DGadgetPushButtonImageDrawOne`'s overlay states over a cameo at
/// `r`: nothing while disabled or without both images.
pub fn overlay_states(
    frame: &mut HudFrame,
    chrome: &Chrome,
    r: [f32; 4],
    enabled: bool,
    hilited: bool,
    selected: bool,
) {
    let (Some(push), Some(hilite)) = (&chrome.cameo_push, &chrome.cameo_hilited) else {
        return;
    };
    let look = Look {
        enabled,
        hilited,
        selected,
    };
    let overlay = match look.overlay() {
        None => return,
        Some(true) => push,
        Some(false) => hilite,
    };
    let [x, y, w, h] = r;
    frame.image(overlay, x, y, w, h, [1.0; 4]);
}

/// The production queue in `ButtonQueueNN`, over the right HUD.
pub fn draw_queue_in(
    frame: &mut HudFrame,
    bar: &Bar,
    layout: &Layout,
    chrome: Option<&Chrome>,
    hover: Option<Hit>,
) {
    for (i, (item, r)) in bar.queue.iter().zip(&layout.queue).enumerate() {
        let [qx, qy, qw, qh] = *r;
        if qw <= 0.0 {
            continue;
        }
        match &item.image {
            Some(image) => frame.image(image, qx, qy, qw, qh, [1.0; 4]),
            None => frame.text(qx + 2.0, qy + 3.0, 1.0, &fit(&item.label, 7), [0.9; 4]),
        }
        if let Some(overlay) = &item.overlay {
            frame.image(overlay, qx, qy, qw, qh, [1.0; 4]);
        }
        if i == 0 {
            // `updateContextCommand`: `GadgetButtonDrawInverseClock` over
            // `ButtonQueue01` with the percent complete (an `Int`, the
            // `Real` truncated), `drawRemainingRectClock` in
            // `BuildUpClockColor`.
            let percent = item.percent as i32;
            frame.remaining_rect_clock(*r, percent, [0.0, 0.0, 0.0, 160.0 / 255.0]);
        }
        // A queue button with an item uses the overlay states
        // (`populateBuildQueue`).
        if let Some(chrome) = chrome {
            overlay_states(frame, chrome, *r, true, hover == Some(Hit::Queue(i)), false);
        }
    }
}

/// The label fitted to `chars` characters.
pub(super) fn fit(label: &str, chars: usize) -> String {
    label.chars().take(chars).collect()
}

pub fn draw(frame: &mut HudFrame, bar: &Bar, layout: &Layout, hover: Option<Hit>) {
    let [x, y, w, h] = layout.panel;
    frame.rect(x, y, w, h, [0.06, 0.07, 0.09, 0.82]);
    frame.frame(x, y, w, h, 1.0, [0.55, 0.6, 0.7, 0.9]);
    let name = if bar.group.is_empty() {
        bar.name.clone()
    } else {
        let kinds: Vec<String> = bar
            .group
            .iter()
            .map(|g| format!("{} {}", g.count, g.label.to_uppercase()))
            .collect();
        format!("{}: {}", bar.name, kinds.join(", "))
    };
    let chars = ((w - 12.0) / HudFrame::text_width("M", 1.5)).max(8.0) as usize;
    frame.text(
        x + 6.0,
        y + 4.0,
        1.5,
        &fit(&name, chars),
        [0.9, 0.92, 1.0, 1.0],
    );
    for (i, (button, r)) in bar.buttons.iter().zip(&layout.buttons).enumerate() {
        let [bx, by, bw, bh] = *r;
        frame.rect(bx, by, bw, bh, [0.16, 0.18, 0.22, 1.0]);
        let tint = if button.enabled {
            [1.0; 4]
        } else {
            [0.35, 0.35, 0.35, 1.0]
        };
        match &button.image {
            Some(image) => frame.image(image, bx, by, bw, bh, tint),
            None => {
                let c = if button.enabled { 0.9 } else { 0.45 };
                frame.text(
                    bx + 3.0,
                    by + 4.0,
                    1.0,
                    &fit(&button.label, 9),
                    [c, c, c, 1.0],
                );
                if button.label.chars().count() > 9 {
                    let rest: String = button.label.chars().skip(9).take(9).collect();
                    frame.text(bx + 3.0, by + 14.0, 1.0, &rest, [c, c, c, 1.0]);
                }
            }
        }
        if button.cost > 0 {
            let text = format!("${}", button.cost);
            let tw = HudFrame::text_width(&text, 1.0);
            frame.rect(
                bx + bw - tw - 4.0,
                by + bh - 11.0,
                tw + 4.0,
                11.0,
                [0.0, 0.0, 0.0, 0.7],
            );
            let c = if button.enabled {
                [1.0, 0.9, 0.35, 1.0]
            } else {
                [0.6, 0.55, 0.4, 1.0]
            };
            frame.text(bx + bw - tw - 2.0, by + bh - 9.0, 1.0, &text, c);
        }
        if let Availability::NotReady(done) = button.availability {
            // `GadgetButtonDrawInverseClock`: what is left to charge stays
            // dark, shrinking from the top.
            let left = (1.0 - done).clamp(0.0, 1.0);
            frame.rect(bx, by, bw, bh * left, [0.0, 0.0, 0.0, 0.6]);
            let text = format!("{:.0}%", done * 100.0);
            frame.text(bx + 3.0, by + bh - 20.0, 1.0, &text, [0.8, 0.9, 1.0, 1.0]);
        }
        let outline = if hover == Some(Hit::Button(i)) && button.enabled {
            [1.0, 1.0, 0.6, 1.0]
        } else if button.availability == Availability::Active {
            [0.4, 1.0, 0.45, 1.0]
        } else {
            [0.35, 0.4, 0.5, 1.0]
        };
        frame.frame(bx, by, bw, bh, 1.0, outline);
    }
    for (i, (item, r)) in bar.queue.iter().zip(&layout.queue).enumerate() {
        let [qx, qy, qw, qh] = *r;
        frame.rect(qx, qy, qw, qh, [0.16, 0.18, 0.22, 1.0]);
        match &item.image {
            Some(image) => frame.image(image, qx, qy, qw, qh, [1.0; 4]),
            None => frame.text(qx + 2.0, qy + 3.0, 1.0, &fit(&item.label, 7), [0.9; 4]),
        }
        if let Some(overlay) = &item.overlay {
            frame.image(overlay, qx, qy, qw, qh, [1.0; 4]);
        }
        // `getPercentComplete` as a bar along the bottom, and on top for
        // the head of the queue.
        frame.rect(qx, qy + qh - 6.0, qw, 6.0, [0.0, 0.0, 0.0, 0.75]);
        frame.rect(
            qx,
            qy + qh - 6.0,
            qw * item.percent / 100.0,
            6.0,
            [0.3, 0.9, 0.35, 1.0],
        );
        if i == 0 {
            // Above the progress bar, clear of the label.
            let text = format!("{:.0}%", item.percent);
            let tw = HudFrame::text_width(&text, 1.0);
            frame.rect(
                qx + qw - tw - 3.0,
                qy + qh - 16.0,
                tw + 3.0,
                10.0,
                [0.0, 0.0, 0.0, 0.7],
            );
            frame.text(qx + qw - tw - 1.0, qy + qh - 15.0, 1.0, &text, [1.0; 4]);
        }
        let outline = if hover == Some(Hit::Queue(i)) {
            [1.0, 0.5, 0.4, 1.0]
        } else {
            [0.35, 0.4, 0.5, 1.0]
        };
        frame.frame(qx, qy, qw, qh, 1.0, outline);
    }
}

/// The height of the money strip along the top.
pub const RESOURCE_HEIGHT: f32 = 24.0;

/// The money along the top (the power meter is `power::draw`).
pub fn draw_resources(frame: &mut HudFrame, width: f32, money: u32) {
    let text = format!("${money}");
    let scale = 2.0;
    let tw = HudFrame::text_width(&text, scale);
    let x = (width - tw) / 2.0;
    frame.rect(
        x - 10.0,
        0.0,
        tw + 20.0,
        RESOURCE_HEIGHT,
        [0.05, 0.06, 0.08, 0.8],
    );
    frame.text(x, 5.0, scale, &text, [1.0, 0.88, 0.3, 1.0]);
}
