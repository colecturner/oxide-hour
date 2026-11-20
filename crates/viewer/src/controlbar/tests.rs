#[test]
fn the_help_popup_grows_to_its_text_and_keeps_its_least_height() {
    // 1024x768: the parent 77 pixels high, the description 25. One
    // line of 15 pixels leaves it at 102; six lines take 90.
    assert_eq!(help_popup_growth(77.0, 25.0, 15.0), 25.0);
    assert_eq!(help_popup_growth(77.0, 25.0, 90.0), 65.0);
    assert_eq!(help_popup_growth(77.0, 25.0, 0.0), 25.0);
}

use super::*;

fn bar(buttons: usize, queue: usize, factory: bool) -> Bar {
    let button = Button {
        action: Action::Sell,
        label: "SELL".into(),
        image: None,
        enabled: true,
        availability: Availability::Available,
        cost: 0,
        economy: false,
        view_angle: 0.0,
        slot: 0,
        border: 0,
        cursors: Default::default(),
        text_label: Vec::new(),
        description_label: Vec::new(),
        requires: Vec::new(),
        overlay: None,
        empty_exit: false,
    };
    let item = QueueItem {
        label: "DOZER".into(),
        image: None,
        percent: 50.0,
        production_id: 1,
        upgrade_key: None,
        overlay: None,
    };
    Bar {
        object: 1,
        name: "X".into(),
        buttons: vec![button; buttons],
        queue: vec![item; queue],
        factory,
        next_production_id: 2,
        group: Vec::new(),
        portrait: None,
        portrait_overlay: None,
        upgrade_cameos: Default::default(),
        ocl_timer: None,
    }
}

#[test]
fn the_ocl_timer_reads_minutes_and_padded_seconds() {
    let format = "Time Until Next Drop: %d:%d";
    let padded = "Time Until Next Drop: %d:0%d";
    let t = |seconds, percent| OclTimer { seconds, percent };
    assert_eq!(
        t(125, 0.5).text(format, padded),
        "Time Until Next Drop: 2:05"
    );
    assert_eq!(
        t(70, 0.5).text(format, padded),
        "Time Until Next Drop: 1:10"
    );
    assert_eq!(t(9, 0.5).text(format, padded), "Time Until Next Drop: 0:09");
    // `(Int)(percent * 100)` truncates.
    assert_eq!(t(0, 0.999).progress(), 99);
    assert_eq!(t(0, f32::NAN).progress(), 0);
}

#[test]
fn hotkeys_are_the_letter_after_the_ampersand() {
    assert_eq!(hotkey_of("Cold Fusion &Reactor"), Some('r'));
    assert_eq!(hotkey_of("Ran&ger"), Some('g'));
    assert_eq!(hotkey_of("&Attack Move"), Some('a'));
    assert_eq!(hotkey_of("Sell"), None);
    assert_eq!(hotkey_of("End&"), None);
}

#[test]
fn the_tooltip_shows_the_frame_after_its_wait_and_hides_on_leaving() {
    let a = Some((TipWindow::Button(0), 1, true));
    let b = Some((TipWindow::Chrome("MoneyDisplay"), 100, false));
    let mut w = TooltipWait::default();
    let mut f = |under, now| w.frame(under, false, false, now);
    // The first frame over a button only starts its wait.
    assert!(!f(a, 1000));
    // 1000 + 1 < 1001 fails; a millisecond later it passes.
    assert!(!f(a, 1001));
    assert!(f(a, 1002));
    assert!(f(a, 5000));
    // Another window hides it, then waits its own 100 ms.
    assert!(!f(b, 5001));
    assert!(!f(b, 5002));
    assert!(!f(b, 5102));
    assert!(f(b, 5103));
    // Off every tooltip window, the update hides it.
    assert!(!f(None, 5104));
    assert!(!f(b, 5105));
}

#[test]
fn a_replay_shows_a_push_buttons_tooltip_only_when_the_ui_is_dirty() {
    let a = Some((TipWindow::Button(2), 1, true));
    let money = Some((TipWindow::Chrome("MoneyDisplay"), -1, false));
    let mut w = TooltipWait::default();
    assert!(!w.frame(a, true, false, 0));
    assert!(!w.frame(a, true, false, 10));
    assert!(!w.frame(a, true, false, 20));
    // `repopulateBuildTooltipLayout` shows it, and hovering keeps it.
    assert!(w.frame(a, true, true, 30));
    assert!(w.frame(a, true, false, 40));
    assert!(!w.frame(None, true, false, 50));
    // A static text is no push button: shown as in a game.
    assert!(!w.frame(money, true, false, 60));
    assert!(w.frame(money, true, false, 61));
    let mut w = TooltipWait::default();
    assert!(!w.frame(money, true, false, 0));
    assert!(!w.frame(None, true, true, 1));
}

#[test]
fn a_default_delay_of_minus_one_passes_on_the_next_frame() {
    let c = Some((TipWindow::Chrome("PopupCommunicator"), -1, true));
    let mut w = TooltipWait::default();
    assert!(!w.frame(c, false, false, 7));
    assert!(w.frame(c, false, false, 7));
}

#[test]
fn tooltip_text_wraps_at_line_ends_and_words() {
    let lines = wrap("Provides power \n \n Power Supplied: 5", 1.0, 1000.0);
    assert_eq!(lines, ["Provides power", "", "Power Supplied: 5"]);
    let narrow = wrap("one two three", 1.0, HudFrame::text_width("one two", 1.0));
    assert_eq!(narrow, ["one two", "three"]);
}

#[test]
fn faction_prefixes_come_off_labels() {
    assert_eq!(short_name(b"AmericaPowerPlant"), "PowerPlant");
    assert_eq!(short_name(b"AmericaVehicleDozer"), "Dozer");
    assert_eq!(short_name(b"Upgrade_AmericaRadar"), "Radar");
    assert_eq!(short_name(b"AirF_AmericaInfantryRanger"), "Ranger");
    assert_eq!(short_name(b"GLAInfantryWorker"), "Worker");
}

#[test]
fn buttons_and_queue_hit_where_they_are_laid_out() {
    let b = bar(9, 4, true);
    let l = layout(&b, 1280.0, 800.0);
    assert_eq!(l.buttons.len(), 9);
    assert_eq!(l.queue.len(), 4);
    // The panel sits on the bottom edge, centred.
    assert_eq!(l.panel[1] + l.panel[3], 800.0);
    assert!((l.panel[0] * 2.0 + l.panel[2] - 1280.0).abs() < 1e-3);
    // The eighth button starts the second row.
    assert_eq!(l.buttons[7][0], l.buttons[0][0]);
    assert!(l.buttons[7][1] > l.buttons[0][1]);
    let centre = |r: [f32; 4]| [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0];
    assert_eq!(hit(&l, centre(l.buttons[8])), Some(Hit::Button(8)));
    assert_eq!(hit(&l, centre(l.queue[3])), Some(Hit::Queue(3)));
    assert_eq!(
        hit(&l, [l.panel[0] + 1.0, l.panel[1] + 1.0]),
        Some(Hit::Panel)
    );
    assert_eq!(hit(&l, [5.0, 5.0]), None);
}

#[test]
fn the_icon_animations_load_with_every_frame() {
    // Needs the game's install; skipped without it.
    let Ok(mut fs) =
        oxide_hour_tools::headless::InstallPaths::from_env().and_then(|p| p.open_file_system())
    else {
        return;
    };
    let mut images = ImageLoader::new(&mut fs);
    let library = crate::anim2d::Library::new(images.animations(&mut fs));
    for kind in crate::anim2d::Kind::ALL {
        let t = library
            .templates
            .get(&kind)
            .unwrap_or_else(|| panic!("{kind:?}"));
        assert!(t.frames.iter().all(Option::is_some), "{kind:?}");
    }
    let heal = &library.templates[&crate::anim2d::Kind::DefaultHeal];
    // `LOOP`, 30 ms (one frame), random start, 16 frames.
    assert_eq!((heal.mode, heal.delay, heal.random_start), (3, 1, true));
    assert_eq!(heal.frames.len(), 16);
    let timed = &library.templates[&crate::anim2d::Kind::BombTimed];
    assert_eq!((timed.mode, timed.delay, timed.frames.len()), (1, 30, 21));
}

#[test]
fn veterancy_images_load_at_their_mapped_size() {
    // Needs the game's install; skipped without it.
    let Ok(mut fs) =
        oxide_hour_tools::headless::InstallPaths::from_env().and_then(|p| p.open_file_system())
    else {
        return;
    };
    let mut images = ImageLoader::new(&mut fs);
    let sizes: Vec<_> = [&b"SCVeter1"[..], b"SCVeter2", b"SCVeter3"]
        .iter()
        .map(|n| images.find_sized(&mut fs, n).map(|(_, size)| size))
        .collect();
    assert_eq!(
        sizes,
        [Some([5.0, 5.0]), Some([5.0, 8.0]), Some([5.0, 11.0])]
    );
}

#[test]
fn the_secret_units_cameos_are_built_in() {
    // Needs the game's install (the stock images load first); skipped
    // without it.
    let Ok(mut fs) =
        oxide_hour_tools::headless::InstallPaths::from_env().and_then(|p| p.open_file_system())
    else {
        return;
    };
    let mut images = ImageLoader::new(&mut fs);
    let sizes: Vec<_> = [
        &b"IDTectPortrait_L"[..],
        b"IDTectButton",
        b"IDTectBreath",
        b"IDTectStomp",
        b"IDTectRoar",
        b"IDTectBurrow",
    ]
    .iter()
    .map(|n| images.find_sized(&mut fs, n).map(|(_, size)| size))
    .collect();
    let button = Some([60.0, 48.0]);
    assert_eq!(
        sizes,
        [Some([120.0, 96.0]), button, button, button, button, button]
    );
}

#[test]
fn a_non_factory_has_no_queue_column() {
    let a = layout(&bar(3, 0, false), 1280.0, 800.0);
    let b = layout(&bar(3, 0, true), 1280.0, 800.0);
    assert!(a.panel[2] < b.panel[2]);
}
