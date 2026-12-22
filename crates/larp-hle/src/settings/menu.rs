//! The settings menu over the game: toggled with F10, driven by a pad's
//! d-pad or left stick, A, B, Y and the shoulders, by the keyboard's arrows,
//! Enter, Escape, Delete, Tab and the page keys, or by the mouse
//! (`crate::modules::gameinput` gives the buttons held at each of its
//! polls). The menu takes the input while open and through release of the
//! closing press. Other held inputs can delay handoff only briefly. Drawn by
//! `larp_gpu::overlay::sheet`; its sections are in [`layout`] and its words
//! in [`lang`].

mod lang;
mod layout;
mod mouse;

use std::time::{Duration, Instant};

use larp_game::settings::{Page, Setting, Target, When};
use larp_gpu::overlay::sheet::{Item as Line, Kind, ROWS, Sheet};
use larp_gpu::overlay::{self, Tone};

use crate::modules::gameinput::mnk;
use crate::vehicle::AutoCenterMode;

use self::lang::{tr, with};
use self::layout::{ENGINE, Group, Item, KEYBOARD, PAGES};
use super::{Opt, Pick, QUEUED, State, save_choice, state};

/// The menu's actions, as bits of what is held.
pub const UP: u32 = 1;
pub const DOWN: u32 = 2;
pub const LEFT: u32 = 4;
pub const RIGHT: u32 = 8;
pub const CONFIRM: u32 = 0x10;
pub const BACK: u32 = 0x20;
pub const PREV_PAGE: u32 = 0x40;
pub const NEXT_PAGE: u32 = 0x80;
pub const TOGGLE: u32 = 0x100;
/// F7 switches the `first_person` option even when the menu is closed.
pub const FIRST_PERSON: u32 = 0x200;
/// Keep each host slot and the selected HID input distinct from Escape
/// until we compute navigation edges. Only the closing sources get a hold.
pub(crate) const PAD_BACK: u32 = 0x400;
pub(crate) const BACK_PADS: usize = 5;
pub(crate) const SCRIPT_BACK: u32 = PAD_BACK << BACK_PADS;
const BACK_SOURCES: u32 = BACK | SCRIPT_BACK | (((1 << BACK_PADS) - 1) * PAD_BACK);
/// The selected row back to its normal value.
pub const RESET: u32 = SCRIPT_BACK << 1;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BackPads {
    pub held: u32,
    pub ids: [u64; BACK_PADS],
}

const DIRECTIONS: u32 = UP | DOWN | LEFT | RIGHT;
/// A direction held repeats after this, then this often.
const REPEAT_AFTER: Duration = Duration::from_millis(350);
const REPEAT_EVERY: Duration = Duration::from_millis(90);
/// Bound the wait for neutral input after closing (#1078, @oVolkra's #1118).
const SWALLOW_MAX: Duration = Duration::from_millis(350);
/// A changed value is saved and applied once it has rested this long, so
/// that going through several values writes the file once. The longer one is
/// for those the title makes its renderer's resources again for.
const SETTLE: Duration = Duration::from_millis(250);
const SETTLE_RESET: Duration = Duration::from_millis(700);

const AIM_SENS_STEPS: &[f32] = &[
    0.0004, 0.0006, 0.0008, 0.0010, 0.0012, 0.0015, 0.0018, 0.0022, 0.0026, 0.0030, 0.0040, 0.0050,
    0.0060,
];

const STICK_SENS_STEPS: &[f32] = &[0.045, 0.075, 0.100, 0.135, 0.175, 0.220, 0.280, 0.350];

/// A setting of `bindings.ini`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Control {
    AimSensitivity,
    StickSensitivity,
    InvertY,
    SprintMode,
    KeyboardDriving,
    VehicleAutoCenter,
    NativeActions,
    WheelWeaponSwitch,
    AutoPadLayout,
    Prompts,
}

impl Control {
    const fn key(self) -> &'static str {
        match self {
            Control::AimSensitivity => "AimSensitivity",
            Control::StickSensitivity => "Sensitivity",
            Control::InvertY => "InvertY",
            Control::SprintMode => "SprintMode",
            Control::KeyboardDriving => "KeyboardDriving",
            Control::VehicleAutoCenter => "VehicleAutoCenter",
            Control::NativeActions => "NativeActions",
            Control::WheelWeaponSwitch => "WheelWeaponSwitch",
            Control::AutoPadLayout => "AutoPadLayout",
            Control::Prompts => "Prompts",
        }
    }

    const fn count(self) -> usize {
        match self {
            Control::AimSensitivity => AIM_SENS_STEPS.len(),
            Control::StickSensitivity => STICK_SENS_STEPS.len(),
            Control::InvertY
            | Control::KeyboardDriving
            | Control::NativeActions
            | Control::AutoPadLayout
            | Control::WheelWeaponSwitch => 2,
            Control::SprintMode => mnk::SprintMode::ALL.len(),
            Control::VehicleAutoCenter => 3,
            Control::Prompts => mnk::PromptMode::ALL.len(),
        }
    }

    /// The value `bindings.ini` starts with.
    fn normal(self) -> usize {
        match self {
            Control::AimSensitivity => nearest_idx(AIM_SENS_STEPS, 0.0015),
            Control::StickSensitivity => nearest_idx(STICK_SENS_STEPS, 0.135),
            Control::InvertY | Control::SprintMode | Control::Prompts => 0,
            Control::KeyboardDriving
            | Control::NativeActions
            | Control::WheelWeaponSwitch
            | Control::AutoPadLayout
            | Control::VehicleAutoCenter => 1,
        }
    }

    fn current(self) -> usize {
        match self {
            Control::AimSensitivity => nearest_idx(AIM_SENS_STEPS, mnk::aim_sensitivity()),
            Control::StickSensitivity => nearest_idx(STICK_SENS_STEPS, mnk::stick_sensitivity()),
            Control::InvertY => usize::from(mnk::invert_y()),
            Control::SprintMode => {
                mnk::SprintMode::ALL.iter().position(|&m| m == mnk::sprint_mode()).unwrap_or(0)
            }
            Control::KeyboardDriving => usize::from(mnk::keyboard_driving_setting()),
            Control::VehicleAutoCenter => match mnk::vehicle_auto_center_mode() {
                AutoCenterMode::Off => 0,
                AutoCenterMode::Auto => 1,
                AutoCenterMode::On => 2,
            },
            Control::NativeActions => usize::from(mnk::native_actions_enabled()),
            Control::WheelWeaponSwitch => usize::from(mnk::wheel_weapon_switch_enabled()),
            Control::AutoPadLayout => usize::from(mnk::auto_pad_layout_enabled()),
            Control::Prompts => {
                mnk::PromptMode::ALL.iter().position(|&m| m == mnk::prompt_mode()).unwrap_or(0)
            }
        }
    }

    fn bar(self) -> bool {
        matches!(self, Control::AimSensitivity | Control::StickSensitivity)
    }

    fn text(self, at: usize) -> String {
        match self {
            Control::AimSensitivity | Control::StickSensitivity => (at + 1).to_string(),
            Control::SprintMode => tr(["val.sprint.tap", "val.sprint.holda", "val.sprint.click", "val.sprint.hold"][at.min(3)]).to_owned(),
            Control::VehicleAutoCenter => tr(["val.never", "val.auto", "val.always"][at.min(2)]).to_owned(),
            Control::Prompts => match at {
                0 => tr("val.auto").to_owned(),
                1 => tr("val.keys").to_owned(),
                2 => "Xbox".to_owned(),
                _ => "PlayStation".to_owned(),
            },
            _ => switch(at != 0).to_owned(),
        }
    }

    fn save(self, at: usize) -> Result<std::path::PathBuf, String> {
        let at = at.min(self.count() - 1);
        match self {
            Control::AimSensitivity => mnk::set_aim_sensitivity(AIM_SENS_STEPS[at]),
            Control::StickSensitivity => mnk::set_stick_sensitivity(STICK_SENS_STEPS[at]),
            Control::InvertY => mnk::set_invert_y(at != 0),
            Control::SprintMode => mnk::set_sprint_mode(mnk::SprintMode::ALL[at]),
            Control::KeyboardDriving => mnk::set_keyboard_driving(at != 0),
            Control::VehicleAutoCenter => {
                mnk::set_vehicle_auto_center_mode([AutoCenterMode::Off, AutoCenterMode::Auto, AutoCenterMode::On][at])
            }
            Control::NativeActions => mnk::set_native_actions_enabled(at != 0),
            Control::WheelWeaponSwitch => mnk::set_wheel_weapon_switch_enabled(at != 0),
            Control::AutoPadLayout => mnk::set_auto_pad_layout(at != 0),
            Control::Prompts => mnk::set_prompt_mode(mnk::PromptMode::ALL[at]),
        }
    }
}

fn nearest_idx(steps: &[f32], cur: f32) -> usize {
    steps
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (*a - cur).abs().total_cmp(&(*b - cur).abs()))
        .map_or(0, |(i, _)| i)
}

/// A row of the list in view.
#[derive(Clone, Copy)]
enum Entry {
    /// One of the state's options, and whether it belongs to the one above.
    Opt(usize, bool),
    Control(Control),
    Group(&'static Group),
    Bind(usize),
    ResetKeys,
}

impl Entry {
    /// Left and right change it.
    fn has_values(&self) -> bool {
        matches!(self, Entry::Opt(..) | Entry::Control(_))
    }

    fn same(&self, other: &Entry) -> bool {
        match (self, other) {
            (Entry::Opt(a, _), Entry::Opt(b, _)) => a == b,
            (Entry::Control(a), Entry::Control(b)) => a == b,
            _ => false,
        }
    }
}

/// A value chosen but not yet saved.
struct Pending {
    entry: Entry,
    /// Its place among the row's values.
    at: usize,
    due: Instant,
}

#[derive(Debug)]
struct Rebind {
    control_idx: usize,
    /// Wait for the Enter/A press that started rebinding to be released first.
    wait_release: bool,
    /// A key already down when capture starts is not the player's next press.
    ignored: Vec<u8>,
}

impl Rebind {
    fn next_key(&mut self, raw_vks: &[u8]) -> Option<u8> {
        self.ignored.retain(|key| raw_vks.contains(key));
        let mut fresh = raw_vks.iter().copied().filter(|vk| *vk != 0 && !self.ignored.contains(vk));
        fresh.clone().find(|&vk| !matches!(vk, 0x10..=0x12 | 0xA0..=0xA5)).or_else(|| fresh.next())
    }
}

struct CloseHold {
    /// Only closing buttons held continuously since close can outlast the deadline.
    sources: u32,
    deadline: Instant,
}

#[derive(Default)]
pub(super) struct Menu {
    open: bool,
    page: usize,
    /// The row selected on each page.
    cursor: [usize; PAGES.len()],
    /// The list open over the page, and the row selected in it.
    group: Option<&'static Group>,
    inner: usize,
    /// The first row in view.
    top: usize,
    pending: Option<Pending>,
    mouse: mouse::Mouse,
    /// The last input came from a pad: its buttons are named in the hints.
    pad: bool,
    /// The prompt style this run started with.
    prompts: Option<usize>,
    /// While listening for a key or Mouse1..Mouse5 click to rebind.
    rebind: Option<Rebind>,
    /// What was held at the last poll.
    held: u32,
    back_ids: [u64; BACK_PADS],
    /// The direction repeating and when it repeats next.
    repeat: Option<(u32, Instant)>,
    swallow: Option<CloseHold>,
    /// A line in place of the selected row's last one (feedback).
    note: Option<String>,
}

impl Menu {
    fn to_page(&mut self, page: usize) {
        self.page = page.min(PAGES.len() - 1);
        self.group = None;
        self.top = 0;
    }

    fn cursor(&mut self) -> &mut usize {
        if self.group.is_some() { &mut self.inner } else { &mut self.cursor[self.page] }
    }
}

fn switch(on: bool) -> &'static str {
    tr(if on { "val.on" } else { "val.off" })
}

/// Whether the menu leaves an option out: only NVIDIA cards have these.
fn nvidia_only(target: Target) -> bool {
    matches!(target, Target::Sharpener | Target::RayReconstruction | Target::Reflex)
}

/// Whether the menu leaves the choice out: native size where the active
/// profile, output or backend cannot use it, DLSS on another maker's card.
/// The file's value stays as it is.
fn hidden(def: &Setting, choice: usize) -> bool {
    let c = &def.choices[choice];
    match def.target {
        Target::UpscalerScale => c.value == 1.0 && !larp_gpu::dlss::native_available(),
        Target::Upscaler | Target::FrameGenerator => c.text == "dlss" && !overlay::nvidia(),
        _ => false,
    }
}

/// The choice an option left at default comes to, where it is one of them.
fn normal(o: &Opt) -> Option<usize> {
    let named = |text: &str| o.def.choices.iter().position(|c| c.text == text);
    match o.def.target {
        _ if o.def.page == Page::Untested => None,
        Target::Upscaler => if overlay::nvidia() { None } else { named("fsr") },
        Target::HdrPaperWhite => named("150"),
        Target::Field { .. } => {
            let title = o.title?;
            o.def.choices.iter().position(|c| (c.value - title).abs() < 1e-4)
        }
        target => named(target.layer_default()?),
    }
}

/// The values of an option in the menu's order, less to more. `None`, the
/// default, only has a place of its own where it comes to no choice.
fn stops(o: &Opt) -> Vec<Pick> {
    let mut stops: Vec<Pick> = (0..o.def.choices.len()).filter(|&i| !hidden(o.def, i)).map(Some).collect();
    // The file lists these from the best down.
    if matches!(o.def.target, Target::UpscalerScale | Target::TextureDetail) {
        stops.reverse();
    }
    if normal(o).is_none() {
        stops.insert(0, None);
    }
    stops
}

/// Where a value of the option is among its [`stops`].
fn place(o: &Opt, stops: &[Pick], pick: Pick) -> usize {
    let find = |pick: Pick| stops.iter().position(|&s| s == pick);
    find(pick)
        // A saved Native may have come from a different profile.
        .or_else(|| match o.def.target {
            Target::UpscalerScale if pick.is_some() => find(o.def.choices.iter().position(|c| c.text == "quality")),
            _ => None,
        })
        .or_else(|| find(normal(o)))
        .unwrap_or(0)
}

/// Whether the option's values are steps of an amount, drawn as a track.
fn bar(def: &Setting) -> bool {
    def.target == Target::Sharpening
        || (def.choices.len() >= 5 && def.choices.iter().all(|c| c.text.trim_end_matches('%').parse::<f64>().is_ok()))
}

fn percent(part: f64) -> String {
    with("percent", &(part * 100.0).round().to_string())
}

fn choice_text(def: &Setting, choice: usize) -> String {
    let c = &def.choices[choice];
    if let Some(own) = lang::get(&format!("val.{}.{}", def.key, c.text)) {
        return own.to_owned();
    }
    match (def.target, c.text) {
        (Target::Sharpening, _) => percent(c.value),
        (_, text) if text.ends_with('%') || def.key == "motion_blur_scale" => percent(c.value),
        (Target::Fov(_) | Target::FirstPersonFov, text) => format!("{text}°"),
        (_, "off") => switch(false).to_owned(),
        (_, "on") => switch(true).to_owned(),
        (_, "low") => tr("val.low").to_owned(),
        (_, "medium") => tr("val.medium").to_owned(),
        (_, "high") => tr("val.high").to_owned(),
        (_, "ultra") => tr("val.ultra").to_owned(),
        (_, "dlss" | "fsr" | "rcas" | "cas" | "mvfg") => c.text.to_ascii_uppercase(),
        (_, "xess") => "XeSS".to_owned(),
        (_, "dittosr" | "ditto") => "DittoSR".to_owned(),
        (_, text) => text.to_owned(),
    }
}

fn stop_text(o: &Opt, stop: Pick) -> String {
    match (stop, o.def.target) {
        (Some(i), _) => choice_text(o.def, i),
        (None, Target::Upscaler | Target::FrameGenerator) => tr("val.auto").to_owned(),
        (None, Target::HdrPeakNits) => tr("val.display").to_owned(),
        (None, _) => tr("val.game").to_owned(),
    }
}

/// The option's normal value; with the title's own number where it is known.
fn normal_text(o: &Opt) -> String {
    let text = stop_text(o, normal(o));
    match o.title.filter(|_| normal(o).is_none()) {
        Some(v) => {
            let choice = o.def.choices.iter().position(|c| (c.value - v).abs() < 1e-4);
            format!("{text} ({})", choice.map_or_else(|| o.number(v), |i| choice_text(o.def, i)))
        }
        None => text,
    }
}

/// The rows of the list open now.
fn entries(s: &State) -> Vec<Entry> {
    let find = |key: &str| s.opts.iter().position(|o| o.def.key == key);
    let mut out = Vec::new();
    for item in s.menu.group.map_or(PAGES[s.menu.page].items, |g| g.items) {
        match *item {
            Item::Opt(key) => out.extend(
                find(key)
                    .filter(|&o| overlay::nvidia() || !nvidia_only(s.opts[o].def.target))
                    .map(|o| Entry::Opt(o, false)),
            ),
            Item::Child(key, parent) => {
                let on = find(parent).is_some_and(|p| {
                    let o = &s.opts[p];
                    let value = o.env.as_ref().map(|e| e.1);
                    let shown = || stops(o)[at(s, Entry::Opt(p, false))].map(|i| o.def.choices[i].value);
                    value.or_else(shown) != Some(0.0)
                });
                out.extend(find(key).filter(|_| on).map(|o| Entry::Opt(o, true)));
            }
            Item::Control(c) => out.push(Entry::Control(c)),
            Item::Group(group) => out.push(Entry::Group(group)),
            Item::Keys => {
                out.extend((0..mnk::CONTROLS.len()).map(Entry::Bind));
                out.push(Entry::ResetKeys);
            }
        }
    }
    out
}

/// The place of the row's value among its values, as the menu shows it.
fn at(s: &State, entry: Entry) -> usize {
    if let Some(p) = s.menu.pending.as_ref().filter(|p| p.entry.same(&entry)) {
        return p.at;
    }
    match entry {
        Entry::Opt(o, _) => place(&s.opts[o], &stops(&s.opts[o]), s.opts[o].wanted),
        Entry::Control(c) => c.current(),
        _ => 0,
    }
}

fn count(s: &State, entry: Entry) -> usize {
    match entry {
        Entry::Opt(o, _) => stops(&s.opts[o]).len(),
        Entry::Control(c) => c.count(),
        _ => 0,
    }
}

fn selected(s: &State) -> usize {
    let at = if s.menu.group.is_some() { s.menu.inner } else { s.menu.cursor[s.menu.page] };
    at.min(entries(s).len().saturating_sub(1))
}

fn notice(s: &State) -> &'static str {
    match s.menu.page {
        ENGINE => tr("notice.engine"),
        KEYBOARD if !mnk::enabled() => tr("notice.keyboard"),
        _ => "",
    }
}

/// How many rows fit under the notice and the way back.
fn room(s: &State) -> usize {
    ROWS - usize::from(!notice(s).is_empty()) - usize::from(s.menu.group.is_some())
}

/// The first row in view, with the selected one in it.
fn view_top(s: &State) -> usize {
    let (at, room) = (selected(s), room(s));
    let last = entries(s).len().saturating_sub(room);
    s.menu.top.clamp((at + 1).saturating_sub(room), at).min(last)
}

fn select(s: &mut State, row: usize) {
    if row != selected(s) {
        commit(s);
        s.menu.top = view_top(s);
        *s.menu.cursor() = row;
    }
}

/// The camera follows these while they change, before they are saved.
fn previews(target: Target) -> bool {
    matches!(target, Target::FirstPersonFov | Target::Fov(_))
}

/// What fixes the row's value from outside of the menu, said in a note.
fn locked(s: &State, entry: Entry) -> Option<String> {
    match entry {
        Entry::Opt(o, _) => {
            let o = &s.opts[o];
            o.env.as_ref().map(|_| with("foot.fixed", o.def.env.unwrap_or_default()))
        }
        Entry::Control(_) | Entry::Bind(_) | Entry::ResetKeys if !mnk::enabled() => {
            Some(tr("notice.keyboard").to_owned())
        }
        _ => None,
    }
}

/// The selected row shows its value `to`; saved once it rests.
fn choose(s: &mut State, entry: Entry, to: usize) {
    if let Some(why) = locked(s, entry) {
        s.menu.note = Some(why);
        return;
    }
    let mut wait = SETTLE;
    if let Entry::Opt(o, _) = entry {
        let o = &s.opts[o];
        if o.when(s.live) != When::Now {
            wait = SETTLE_RESET;
        }
        if previews(o.def.target) {
            super::ours(o.def.target, stops(o)[to].map(|i| o.def.choices[i].value));
        }
    }
    s.menu.pending = Some(Pending { entry, at: to, due: Instant::now() + wait });
}

/// The selected row's value `by` one: an amount stops at its ends, a choice
/// goes round.
fn step(s: &mut State, by: isize) {
    let Some(&entry) = entries(s).get(selected(s)) else { return };
    if !entry.has_values() {
        return;
    }
    let (from, n) = (at(s, entry) as isize, count(s, entry) as isize);
    let track = match entry {
        Entry::Opt(o, _) => bar(s.opts[o].def),
        Entry::Control(c) => c.bar(),
        _ => false,
    };
    let to = if track { (from + by).clamp(0, n - 1) } else { (from + by).rem_euclid(n) };
    choose(s, entry, to as usize);
}

/// The selected row's value at `part` of its track; whether it changed.
fn set_part(s: &mut State, part: f32) -> bool {
    let Some(&entry) = entries(s).get(selected(s)) else { return false };
    let to = (part * count(s, entry).saturating_sub(1) as f32).round() as usize;
    if !entry.has_values() || to == at(s, entry) {
        return false;
    }
    choose(s, entry, to);
    true
}

/// Saves and applies the value that waits for it.
fn commit(s: &mut State) {
    let Some(p) = s.menu.pending.take() else { return };
    match p.entry {
        Entry::Opt(o, _) => {
            let opt = &s.opts[o];
            let stops = stops(opt);
            let to = stops.get(p.at).copied().flatten();
            if place(opt, &stops, opt.wanted) == p.at {
                return;
            }
            // The layer's own default stays one, so that a later version's
            // default is followed.
            let own = opt.def.target.layer_default().is_some() && to == normal(opt);
            change(s, o, if own { None } else { to });
        }
        Entry::Control(c) => {
            if c.current() != p.at {
                save_control(s, c, p.at);
            }
        }
        _ => {}
    }
}

fn save_control(s: &mut State, c: Control, to: usize) {
    let done = c.save(to);
    if done.is_ok() {
        println!("settings       menu: {} -> {to} of {}", c.key(), c.count());
    }
    said(s, done, String::new());
}

/// The note after a change of `bindings.ini`.
fn said(s: &mut State, done: Result<std::path::PathBuf, String>, good: String) {
    s.menu.note = match done {
        Ok(_) if good.is_empty() => None,
        Ok(_) => Some(good),
        Err(e) => {
            tracing::warn!(%e, "settings: bindings.ini not saved");
            Some(tr("note.failed").to_owned())
        }
    };
}

/// The selected row back to its normal value, at once.
fn reset(s: &mut State) {
    let Some(&entry) = entries(s).get(selected(s)) else { return };
    if let Some(why) = locked(s, entry) {
        s.menu.note = Some(why);
        return;
    }
    s.menu.pending = None;
    match entry {
        Entry::Opt(o, _) => {
            let def = s.opts[o].def;
            if previews(def.target) {
                super::ours(def.target, None);
            }
            change(s, o, None);
        }
        Entry::Control(c) if c.current() != c.normal() => save_control(s, c, c.normal()),
        Entry::Bind(i) => {
            let done = mnk::reset_binding(&mnk::CONTROLS[i]);
            said(s, done, String::new());
        }
        _ => {}
    }
}

/// The menu's share of a poll of the input (without raw keyboard keys).
pub fn input(held: u32, anything: bool) -> bool {
    input_with_keys(held, anything, &[])
}

/// The menu's share of a poll of the input: `held` actions, `anything` pressed,
/// and `raw_vks` (currently held keyboard virtual keys for live key rebinding).
/// Returns true if the title is to get no input from this poll.
pub fn input_with_keys(held: u32, anything: bool, raw_vks: &[u8]) -> bool {
    input_with_pad_ids(held, anything, raw_vks, [0; BACK_PADS])
}

pub(crate) fn input_with_pad_ids(held: u32, anything: bool, raw_vks: &[u8], ids: [u64; BACK_PADS]) -> bool {
    let mut guard = state();
    let Some(s) = guard.as_mut() else {
        return false;
    };
    poll_with_pad_ids(s, held, anything, raw_vks, ids)
}

fn poll_with_pad_ids(s: &mut State, held: u32, anything: bool, raw_vks: &[u8], ids: [u64; BACK_PADS]) -> bool {
    // Retire a replaced connection permanently, even if it returns during grace.
    // Leave the navigation mask alone so uninterrupted B is still one Back edge.
    if let Some(hold) = &mut s.menu.swallow {
        for (slot, (&old, &new)) in s.menu.back_ids.iter().zip(&ids).enumerate() {
            if old != new {
                hold.sources &= !(PAD_BACK << slot);
            }
        }
    }
    s.menu.back_ids = ids;
    poll(s, held, anything, raw_vks)
}

fn poll(s: &mut State, held: u32, anything: bool, raw_vks: &[u8]) -> bool {
    // Switching between Escape and B without releasing both is still one
    // Back action, but a different button must not prolong the closing press.
    let escape_pressed = held & BACK != 0 && s.menu.held & BACK == 0;
    let mut pressed = held & !s.menu.held & !BACK_SOURCES;
    if held & BACK_SOURCES != 0 && s.menu.held & BACK_SOURCES == 0 {
        pressed |= BACK;
    }
    s.menu.held = held;
    if held != 0 {
        s.menu.pad = raw_vks.is_empty();
    }

    // F10 is reserved even while waiting for Enter/A to go up or capturing
    // a new binding. Neither a stuck key nor a simultaneous click can trap it.
    if pressed & TOGGLE != 0 {
        if s.menu.open {
            close_with(s, TOGGLE);
        } else {
            s.menu.open = true;
            s.menu.swallow = None;
            s.menu.mouse = mouse::Mouse::default();
            s.menu.prompts.get_or_insert_with(|| Control::Prompts.current());
            show(s);
        }
        return true;
    }

    // While listening for a rebind, capture the next keyboard key or Mouse1..Mouse5 click.
    if s.menu.open
        && let Some(rb) = &mut s.menu.rebind
    {
        // A fresh Escape cancels even on the exact poll that releases
        // Enter/A. Otherwise it becomes an ignored key and a later click
        // or keystroke can silently save a binding.
        if rb.wait_release && !escape_pressed {
            mnk::set_capturing_rebind(false);
            let _ = mnk::take_rebind_mouse_vk();
            if held & CONFIRM == 0 {
                rb.wait_release = false;
                rb.ignored.extend_from_slice(raw_vks);
                mnk::set_capturing_rebind(true);
            }
            return true;
        }
        let mouse = mnk::take_rebind_mouse_vk();
        let key_vk = if escape_pressed { Some(0x1b) } else { mouse.or_else(|| rb.next_key(raw_vks)) };
        if let Some(vk) = key_vk {
            mnk::set_capturing_rebind(false);
            let meta = mnk::CONTROLS[rb.control_idx];
            // The next poll uses rising edges against this poll's held mask.
            // The captured key cannot navigate or repeat until pressed again.
            s.menu.rebind = None;
            s.menu.repeat = None;
            // The click just taken is not one on the menu.
            s.menu.mouse = mouse::Mouse::default();
            if vk == 0x1B /* Esc */ {
                s.menu.note = Some(tr("note.cancelled").to_owned());
            } else if vk == 0x2E /* Delete */ {
                said(s, mnk::set_binding(meta.key, None), tr("note.cleared").to_owned());
            } else {
                let good = with("note.bound", &key_text(&mnk::vk_name(vk)));
                said(s, mnk::set_binding(meta.key, Some(vk)), good);
            }
            show(s);
        }
        return true;
    }

    if pressed & FIRST_PERSON != 0
        && let Some(o) = s.opts.iter().position(|o| o.def.target == Target::FirstPerson)
    {
        commit(s);
        change(s, o, Some(usize::from(!crate::firstperson::on())));
        if s.menu.open {
            show(s);
        }
    }
    if !s.menu.open {
        if let Some(hold) = &mut s.menu.swallow {
            hold.sources &= held;
            if hold.sources != 0 || (anything && Instant::now() < hold.deadline) {
                return true;
            }
            if anything {
                tracing::warn!(keyboard_keys = raw_vks.len(), actions = held,
                    "settings menu: input still held after closing, given back to the title");
            }
            s.menu.swallow = None;
        }
        return false;
    }
    let now = Instant::now();
    let mut act = pressed;
    match s.menu.repeat {
        _ if pressed & DIRECTIONS != 0 => {
            let d = pressed & DIRECTIONS;
            s.menu.repeat = Some((d & d.wrapping_neg(), now + REPEAT_AFTER));
        }
        Some((d, _)) if held & d == 0 => s.menu.repeat = None,
        Some((d, at)) if now >= at => {
            act |= d;
            s.menu.repeat = Some((d, now + REPEAT_EVERY));
        }
        _ => {}
    }
    let mut changed = act != 0;
    if act != 0 {
        act_on(s, act);
    } else {
        changed = mouse::poll(s);
    }
    if s.menu.pending.as_ref().is_some_and(|p| now >= p.due) {
        commit(s);
        changed = true;
    }
    if changed && s.menu.open {
        show(s);
    }
    true
}

fn close(s: &mut State) {
    close_with(s, BACK_SOURCES);
}

fn close_with(s: &mut State, sources: u32) {
    commit(s);
    mnk::set_capturing_rebind(false);
    s.menu.open = false;
    s.menu.rebind = None;
    s.menu.repeat = None;
    s.menu.note = None;
    s.menu.swallow = Some(CloseHold {
        sources: s.menu.held & sources,
        deadline: Instant::now() + SWALLOW_MAX,
    });
    overlay::hide();
}

fn act_on(s: &mut State, act: u32) {
    s.menu.note = None;
    let len = entries(s).len();
    let row = selected(s);
    if act & BACK != 0 {
        commit(s);
        if s.menu.group.take().is_some() {
            s.menu.top = 0;
        } else {
            close(s);
        }
    } else if act & (PREV_PAGE | NEXT_PAGE) != 0 {
        commit(s);
        let by = if act & PREV_PAGE != 0 { PAGES.len() - 1 } else { 1 };
        s.menu.to_page((s.menu.page + by) % PAGES.len());
    } else if len == 0 {
    } else if act & UP != 0 {
        select(s, (row + len - 1) % len);
    } else if act & DOWN != 0 {
        select(s, (row + 1) % len);
    } else if act & LEFT != 0 {
        step(s, -1);
    } else if act & RIGHT != 0 {
        step(s, 1);
    } else if act & RESET != 0 {
        reset(s);
    } else if act & CONFIRM != 0 {
        confirm(s, entries(s)[row]);
    }
}

fn confirm(s: &mut State, entry: Entry) {
    match entry {
        Entry::Opt(..) | Entry::Control(_) => step(s, 1),
        Entry::Group(group) => {
            s.menu.group = Some(group);
            s.menu.inner = 0;
            s.menu.top = 0;
        }
        Entry::Bind(_) | Entry::ResetKeys if !mnk::enabled() => {
            s.menu.note = Some(tr("notice.keyboard").to_owned());
        }
        Entry::Bind(i) => s.menu.rebind = Some(Rebind { control_idx: i, wait_release: true, ignored: Vec::new() }),
        Entry::ResetKeys => said(s, mnk::reset_defaults(), tr("note.reset").to_owned()),
    }
}

/// The file's value of option `o` becomes `to`: written to the file at
/// once, and given to the title at once or at the next start.
fn change(s: &mut State, o: usize, to: Pick) {
    let opt = &mut s.opts[o];
    if opt.wanted == to {
        return;
    }
    let (was, def) = (opt.text(opt.wanted), opt.def);
    let text = to.map_or("default", |i| def.choices[i].text);
    if let Err(e) = save_choice(&s.path, &mut s.file, def, text) {
        // The camera previews before the save. All other choices remain
        // unapplied until it succeeds, so retry stays possible.
        if previews(def.target) {
            super::ours(def.target, opt.written());
        }
        s.menu.note = Some(tr("note.failed").to_owned());
        tracing::warn!(path = %s.path.display(), %e, "settings: menu choice not saved");
        return;
    }
    opt.wanted = to;
    let saved = format!("written to {}", s.path.display());
    let when = match opt.when(s.live) {
        w @ (When::Now | When::Reset) if !def.target.in_block() => {
            opt.running = to;
            super::ours(def.target, to.map(|i| def.choices[i].value));
            if w == When::Now { "at once, by the layer" } else { "at the title's frame reset, which the layer asks for" }
                .to_owned()
        }
        w @ (When::Now | When::Reset) => {
            opt.queued = Some(to);
            QUEUED.store(true, std::sync::atomic::Ordering::Release);
            if w == When::Now { "at once" } else { "at once, by the title's frame reset" }.to_owned()
        }
        When::Start(why) => format!("at the next start ({why})"),
    };
    println!(
        "settings       menu: {} {} -> {}, {when}; {saved}",
        def.key,
        was,
        opt.text(to)
    );
    // What the layer has to say of it (a missing library, say) is for the log.
    let status = super::ours_status(def.target);
    if !status.is_empty() {
        println!("settings       {}: {status}", def.key);
    }
}

/// Whether a restart is still to bring the option's value.
fn waits(s: &State, o: &Opt) -> bool {
    let stops = stops(o);
    o.env.is_none()
        && matches!(o.when(s.live), When::Start(_))
        && place(o, &stops, o.wanted) != place(o, &stops, o.running)
}

/// A key's name in the menu's language.
fn key_text(name: &str) -> String {
    match name {
        "(unbound)" | "(off)" | "none" => tr("val.unbound").to_owned(),
        "Up" => "↑".to_owned(),
        "Down" => "↓".to_owned(),
        "Left" => "←".to_owned(),
        "Right" => "→".to_owned(),
        name => lang::get(&format!("key.{name}")).unwrap_or(name).to_owned(),
    }
}

fn keys_text(names: &str) -> String {
    names.split(", ").map(key_text).collect::<Vec<_>>().join(", ")
}

fn line(s: &State, entry: Entry, listening: bool) -> Line {
    let named = |key: String| tr(&key).to_owned();
    let track = |bar: bool| {
        let last = count(s, entry).saturating_sub(1).max(1);
        bar.then(|| at(s, entry) as f32 / last as f32)
    };
    let mut line = Line {
        name: String::new(),
        value: String::new(),
        mark: None,
        side: String::new(),
        child: false,
        kind: Kind::Value,
    };
    match entry {
        Entry::Opt(o, child) => {
            let o = &s.opts[o];
            line.name = named(format!("name.{}", o.def.key));
            line.child = child;
            if let Some((_, value)) = &o.env {
                let choice = o.def.choices.iter().position(|c| (c.value - value).abs() < 1e-4);
                line.value = choice.map_or_else(|| o.number(*value), |i| choice_text(o.def, i));
                line.side = tr("side.fixed").to_owned();
                line.kind = Kind::Press;
            } else {
                line.value = stop_text(o, stops(o)[at(s, entry)]);
                line.mark = track(bar(o.def));
                if matches!(o.when(s.live), When::Start(_)) {
                    line.side = tr("side.restart").to_owned();
                }
            }
        }
        Entry::Control(c) => {
            line.name = named(format!("name.{}", c.key()));
            line.value = c.text(at(s, entry));
            line.mark = track(c.bar());
            if c == Control::Prompts {
                line.side = tr("side.restart").to_owned();
            }
        }
        Entry::Group(group) => {
            line.name = named(format!("name.group.{}", group.name));
            line.kind = Kind::Open;
        }
        Entry::Bind(i) => {
            let key = mnk::CONTROLS[i].key;
            line.name = named(format!("name.bind.{key}"));
            line.value = if listening { tr("val.press").to_owned() } else { keys_text(&mnk::format_binding(key)) };
            line.kind = Kind::Press;
        }
        Entry::ResetKeys => {
            line.name = tr("name.reset_keys").to_owned();
            line.kind = Kind::Press;
        }
    }
    line
}

/// What the row does, and its normal value and when a change of it applies.
fn detail(s: &State, entry: Entry) -> (String, String) {
    let foot = |normal: String, restart: bool| {
        let when = tr(if restart { "foot.restart" } else { "foot.now" });
        format!("{} {when}", with("foot.normal", &normal))
    };
    match entry {
        Entry::Opt(o, _) => {
            let o = &s.opts[o];
            let text = lang::get(&format!("text.{}", o.def.key)).unwrap_or_else(|| tr("text.engine"));
            let foot = if let Some(why) = locked(s, entry) {
                why
            } else if s.manager.is_none() && o.def.target.in_block() {
                tr("foot.unsupported").to_owned()
            } else {
                foot(normal_text(o), matches!(o.when(s.live), When::Start(_)))
            };
            (text.to_owned(), foot)
        }
        Entry::Control(c) => {
            (tr(&format!("text.{}", c.key())).to_owned(), foot(c.text(c.normal()), c == Control::Prompts))
        }
        Entry::Group(group) => (tr(&format!("text.group.{}", group.name)).to_owned(), tr("foot.open").to_owned()),
        Entry::Bind(i) => {
            let bind = mnk::CONTROLS[i];
            (tr(&format!("text.bind.{}", bind.key)).to_owned(), foot(keys_text(bind.default_text), false))
        }
        Entry::ResetKeys => (tr("text.reset_keys").to_owned(), String::new()),
    }
}

fn hints(s: &State, entry: Option<Entry>) -> Vec<(String, String)> {
    let hint = |key: &str, pad: &str, text: &str| {
        (if s.menu.pad { pad.to_owned() } else { key.to_owned() }, tr(text).to_owned())
    };
    let (delete, enter) = (key_text("Delete"), key_text("Enter"));
    if s.menu.rebind.is_some() {
        // Only a key or a click can be bound, whatever opened the row.
        return vec![("Esc".into(), tr("hint.cancel").into()), (delete, tr("hint.clear").into())];
    }
    let mut out = vec![hint("↑ ↓", "↑ ↓", "hint.move")];
    match entry {
        Some(e) if e.has_values() => out.push(hint("← →", "← →", "hint.change")),
        Some(_) => out.push(hint(&enter, "A", "hint.choose")),
        None => {}
    }
    out.push(hint("Tab", "LB RB", "hint.section"));
    if matches!(entry, Some(Entry::Opt(..) | Entry::Control(_) | Entry::Bind(_))) {
        out.push(hint(&delete, "Y", "hint.normal"));
    }
    out.push(hint("Esc", "B", if s.menu.group.is_some() { "hint.back" } else { "hint.close" }));
    out
}

/// The menu as it stands.
fn sheet(s: &State) -> Sheet {
    let list = entries(s);
    let (row, top, room) = (selected(s), view_top(s), room(s));
    let entry = list.get(row).copied();
    let shown = list.iter().skip(top).take(room);
    let items: Vec<Line> =
        shown.enumerate().map(|(i, &e)| line(s, e, top + i == row && s.menu.rebind.is_some())).collect();
    let (text, foot) = entry.map(|e| detail(s, e)).unwrap_or_default();
    let (foot, foot_tone) = match (&s.menu.note, &s.menu.rebind) {
        (_, Some(_)) => (tr("foot.listening").to_owned(), Tone::Later),
        (Some(note), None) => (note.clone(), Tone::Later),
        _ => (foot, Tone::Dim),
    };
    let prompts = s.menu.prompts.is_some_and(|p| p != Control::Prompts.current());
    let waiting = s.opts.iter().filter(|o| waits(s, o)).count() + usize::from(prompts);
    let len = list.len() as f32;
    Sheet {
        title: tr("title").to_owned(),
        saved: tr("saved").to_owned(),
        tabs: PAGES.iter().map(|p| tr(p.name).to_owned()).collect(),
        tab: s.menu.page,
        notice: notice(s).to_owned(),
        back: s.menu.group.map_or("", |g| tr(&format!("name.group.{}", g.name))).to_owned(),
        selected: row - top,
        view: (list.len() > room).then(|| (top as f32 / len, (top + items.len()) as f32 / len)),
        name: items.get(row - top).map_or_else(String::new, |i| i.name.clone()),
        items,
        text,
        foot,
        foot_tone,
        banner: match waiting {
            0 => String::new(),
            1 => tr("banner.one").to_owned(),
            n => with("banner.many", &n.to_string()),
        },
        hints: hints(s, entry),
        rtl: lang::rtl(),
    }
}

fn show(s: &mut State) {
    s.menu.top = view_top(s);
    overlay::show(sheet(s));
}

/// Gives the performance panel and the shaders' progress the menu's words.
pub(super) fn speak() {
    overlay::speak(lang::get, lang::rtl());
}

/// Chooses `text` for the option `key` as its row does, also where the row
/// is not shown on this card.
#[cfg(test)]
pub(super) fn pick(s: &mut State, key: &str, text: &str) {
    let o = s.opts.iter().position(|o| o.def.key == key).unwrap();
    let to = s.opts[o].def.choices.iter().position(|c| c.text == text).unwrap();
    let at = stops(&s.opts[o]).iter().position(|&p| p == Some(to)).unwrap();
    choose(s, Entry::Opt(o, false), at);
    commit(s);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::file;

    const CONTROLLER: usize = 3;

    fn open_menu() -> State {
        State {
            path: Default::default(),
            file: file::File::parse(""),
            opts: Vec::new(),
            menu: Menu { open: true, ..Menu::default() },
            manager: None,
            live: false,
            applied: false,
        }
    }

    fn menu_with_options() -> State {
        let mut s = open_menu();
        s.opts = crate::settings::options(&s.path, &s.file);
        s
    }

    /// Selects the option `key` on the page or list where it is.
    fn go_to(s: &mut State, key: &str) -> usize {
        for page in 0..PAGES.len() {
            s.menu.to_page(page);
            let lists = PAGES[page].items.iter().filter_map(|i| if let Item::Group(g) = i { Some(Some(*g)) } else { None });
            for group in std::iter::once(None).chain(lists) {
                s.menu.group = group;
                let found = entries(s).iter().enumerate().find_map(|(row, e)| match e {
                    Entry::Opt(o, _) if s.opts[*o].def.key == key => Some((row, *o)),
                    _ => None,
                });
                if let Some((row, o)) = found {
                    *s.menu.cursor() = row;
                    return o;
                }
            }
        }
        panic!("{key} is not in the menu");
    }

    fn row_of(s: &State, want: impl Fn(&Entry) -> bool) -> usize {
        entries(s).iter().position(want).unwrap()
    }

    #[test]
    fn controller_rows_save_and_reset_without_mouse_or_keyboard() {
        // Keep live stick settings, bindings and the overlay private to this test.
        const CHILD: &str = "LARP_TEST_PAD_MENU";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap(), "--nocapture"])
                .env(CHILD, "1")
                .env("LARP_MNK", "0")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed;"),
                "{stdout}{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        assert!(!mnk::enabled());
        let mut s = menu_with_options();
        s.menu.to_page(CONTROLLER);
        let path = std::env::temp_dir().join(format!("larp-pad-menu-{}.ini", std::process::id()));
        let text = "[picture]\n; keep\npanel_scale = 100%\n";
        std::fs::write(&path, text).unwrap();
        s.file = file::File::parse(text);
        for row in 0..4 {
            let entry = entries(&s)[row];
            let Entry::Opt(o, false) = entry else { panic!("row {row}") };
            assert!(matches!(s.opts[o].def.target, Target::StickSensitivity(_) | Target::StickCurve(_)));
            assert_eq!(selected(&s), row);
            let normal = at(&s, entry);
            assert_eq!(stops(&s.opts[o])[normal], super::normal(&s.opts[o]));
            let before = s.file.text();
            // A file cannot be its own parent directory. Saving must fail.
            s.path = path.join("settings.ini");
            act_on(&mut s, RIGHT);
            assert_ne!(at(&s, entry), normal);
            assert_eq!(s.opts[o].wanted, None, "not saved while it may still change");
            commit(&mut s);
            assert_eq!(s.menu.note.as_deref(), Some(tr("note.failed")));
            assert_eq!((s.opts[o].wanted, s.opts[o].running), (None, None));
            assert_eq!((s.file.text(), at(&s, entry)), (before, normal));
            s.path = path.clone();
            // There and back changes nothing; one step is saved on leaving.
            act_on(&mut s, RIGHT);
            act_on(&mut s, LEFT);
            commit(&mut s);
            assert_eq!(s.opts[o].wanted, None);
            act_on(&mut s, RIGHT);
            show(&mut s);
            act_on(&mut s, DOWN);
            let to = s.opts[o].wanted;
            assert!(to.is_some() && s.opts[o].running == to && s.opts[o].queued.is_none());
            let saved = std::fs::read_to_string(&path).unwrap();
            assert!(saved.contains("; keep") && saved.contains("panel_scale = 100%"));
            assert_eq!(crate::settings::options(&path, &file::File::parse(&saved))[o].wanted, to);
            act_on(&mut s, UP);
            act_on(&mut s, RESET);
            assert_eq!((s.opts[o].wanted, s.opts[o].running), (None, None));
            act_on(&mut s, DOWN);
        }
        // The keyboard's own rows say why they do nothing.
        s.menu.to_page(KEYBOARD);
        for act in [RIGHT, RESET] {
            act_on(&mut s, act);
            assert_eq!(s.menu.note.as_deref(), Some(tr("notice.keyboard")));
            assert!(s.menu.pending.is_none());
        }
        let row = row_of(&s, |e| matches!(e, Entry::Group(_)));
        select(&mut s, row);
        act_on(&mut s, CONFIRM);
        assert!(s.menu.group.is_some());
        act_on(&mut s, CONFIRM);
        assert!(s.menu.rebind.is_none() && s.menu.note.is_some());
        act_on(&mut s, UP);
        assert!(matches!(entries(&s)[selected(&s)], Entry::ResetKeys));
        assert_eq!(view_top(&s) + room(&s), entries(&s).len());
        show(&mut s);
        act_on(&mut s, BACK);
        assert!(s.menu.open && s.menu.group.is_none());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn amounts_stop_at_their_ends_and_choices_go_round() {
        let mut s = menu_with_options();
        let o = go_to(&mut s, "crowd_density");
        let entry = Entry::Opt(o, false);
        for _ in 0..30 {
            act_on(&mut s, RIGHT);
        }
        assert_eq!(at(&s, entry), count(&s, entry) - 1);
        assert!(set_part(&mut s, 0.0) && !set_part(&mut s, 0.0));
        act_on(&mut s, LEFT);
        assert_eq!(at(&s, entry), 0);
        s.menu.pending = None;
        let o = go_to(&mut s, "texture_detail");
        let entry = Entry::Opt(o, false);
        assert_eq!(at(&s, entry), 2, "the most detail is at the right");
        act_on(&mut s, RIGHT);
        assert_eq!(at(&s, entry), 0);
        s.menu.pending = None;
    }

    #[test]
    fn the_menu_leaves_out_what_only_other_cards_have() {
        let s = menu_with_options();
        assert!(!overlay::nvidia());
        let shown: Vec<&str> = entries(&s)
            .iter()
            .filter_map(|e| if let Entry::Opt(o, _) = e { Some(s.opts[*o].def.key) } else { None })
            .collect();
        for key in ["reflex", "ray_reconstruction", "upscaler_sharpener"] {
            assert!(!shown.contains(&key), "{key}");
        }
        let o = s.opts.iter().find(|o| o.def.key == "upscaler").unwrap();
        let texts: Vec<String> = stops(o).iter().map(|&p| stop_text(o, p)).collect();
        assert_eq!(texts[1..], ["FSR", "XeSS", "DittoSR"]);
        assert_eq!(normal_text(o), "FSR");
    }

    #[test]
    fn a_switchs_own_rows_show_while_it_is_on() {
        let mut s = menu_with_options();
        let o = go_to(&mut s, "hdr");
        let children = |s: &State| entries(s).iter().filter(|e| matches!(e, Entry::Opt(c, true) if s.opts[*c].def.key.starts_with("hdr"))).count();
        assert_eq!(children(&s), 0);
        act_on(&mut s, RIGHT);
        assert_eq!(children(&s), 2);
        s.menu.pending = None;
        assert_eq!(sheet(&s).banner, "");
        s.opts[o].wanted = Some(1);
        assert_eq!(sheet(&s).banner, tr("banner.one"));
    }

    #[test]
    fn the_pointer_uses_the_same_rows() {
        use larp_gpu::overlay::sheet::Hit;
        let mut s = menu_with_options();
        mouse::press(&mut s, Hit::Tab(ENGINE));
        assert_eq!(s.menu.page, ENGINE);
        mouse::press(&mut s, Hit::Row(1));
        assert!(s.menu.group.is_some_and(|g| g.name == "light"));
        mouse::press(&mut s, Hit::More(0));
        assert!(s.menu.pending.as_ref().is_some_and(|p| p.at == 1));
        s.menu.pending = None;
        mouse::press(&mut s, Hit::Back);
        assert!(s.menu.group.is_none() && s.menu.open);
        mouse::press(&mut s, Hit::Tab(0));
        let row = row_of(&s, |e| matches!(e, Entry::Opt(o, _) if s.opts[*o].def.key == "draw_scale"));
        mouse::press(&mut s, Hit::Track(row, 1.0));
        assert_eq!(selected(&s), row);
        let entry = entries(&s)[row];
        assert_eq!(at(&s, entry), count(&s, entry) - 1);
        s.menu.pending = None;
    }

    #[test]
    fn close_waits_for_the_original_press_even_past_the_deadline() {
        for (action, keys) in [(TOGGLE, &[0x79][..]), (BACK, &[0x1b][..]), (PAD_BACK, &[][..])] {
            let mut s = open_menu();
            assert!(poll(&mut s, action, true, keys));
            assert!(!s.menu.open);
            assert!(poll(&mut s, action, true, keys));
            s.menu.swallow.as_mut().unwrap().deadline = Instant::now();
            assert!(poll(&mut s, action, true, keys));
            assert!(!poll(&mut s, 0, false, &[]));
            assert!(!poll(&mut s, BACK, true, &[0x1b]));
        }
    }

    #[test]
    fn closing_back_follows_only_continuous_visible_connections() {
        use crate::modules::gameinput::back_sample;
        let sample = |reports: &[(u64, bool)]| back_sample(true, Some((1, true)), true, reports);
        let hid = sample(&[(8, true)]);
        let replaced = sample(&[(7, true), (8, false)]);
        let disconnected = sample(&[(7, true)]);
        let overlap = back_sample(false, Some((1, true)), false, &[(8, true)]);
        let host = back_sample(false, Some((1, true)), false, &[]);
        let script = back_sample(false, None, true, &[]);
        let script_on_idle_pad = back_sample(false, Some((1, false)), true, &[]);
        assert_eq!(script_on_idle_pad.held, SCRIPT_BACK);
        let both = back_sample(false, Some((1, true)), true, &[]);
        assert_eq!(hid.held, PAD_BACK << 4);
        assert_eq!(sample(&[(7, false), (8, true)]).held, 0);
        assert_eq!(both.held, PAD_BACK | SCRIPT_BACK);
        assert_eq!(overlap.held, PAD_BACK | (PAD_BACK << 4));
        let read = |s: &mut State, b: BackPads| poll_with_pad_ids(s, b.held, b.held != 0, &[], b.ids);
        for (first, next, last, taken) in [
            (hid, hid, hid, true),
            (hid, replaced, replaced, false),
            (hid, replaced, hid, false),
            (hid, disconnected, disconnected, false),
            (overlap, host, host, true),
            (overlap, hid, hid, true),
            (host, both, script, false),
            (script, both, host, false),
            (script_on_idle_pad, both, host, false),
            (both, script, script, true),
            (host, host, back_sample(false, Some((2, true)), false, &[]), false),
            (both, hid, hid, false),
        ] {
            let mut s = open_menu();
            assert!(read(&mut s, first));
            assert!(!s.menu.open);
            s.menu.swallow.as_mut().unwrap().deadline = Instant::now() + Duration::from_secs(3600);
            assert!(read(&mut s, next));
            s.menu.swallow.as_mut().unwrap().deadline = Instant::now();
            assert_eq!(read(&mut s, last), taken, "{first:?} -> {next:?} -> {last:?}");
        }
    }

    fn poll_back(s: &mut State, sources: u32) -> bool {
        let keys: &[u8] = if sources & BACK != 0 { &[0x1b] } else { &[] };
        poll(s, sources, sources != 0, keys)
    }

    #[test]
    fn back_handoff_without_a_neutral_poll_keeps_only_the_grace_period() {
        for (first, second) in [(BACK, PAD_BACK), (PAD_BACK, BACK), (PAD_BACK, PAD_BACK << 1)] {
            let mut s = open_menu();
            assert!(poll_back(&mut s, first));
            assert!(!s.menu.open);
            assert!(poll_back(&mut s, second));
            s.menu.swallow.as_mut().unwrap().deadline = Instant::now();
            assert!(!poll_back(&mut s, second));
            assert!(s.menu.swallow.is_none());
        }
    }

    #[test]
    fn back_handoff_during_overlap_waits_only_for_continuous_closing_presses() {
        for (first, second) in [(BACK, PAD_BACK), (PAD_BACK, BACK), (PAD_BACK << 4, PAD_BACK << 1)] {
            let mut s = open_menu();
            assert!(poll_back(&mut s, first));
            s.menu.swallow.as_mut().unwrap().deadline = Instant::now();
            assert!(poll_back(&mut s, first | second));
            assert!(!poll_back(&mut s, second));

            // Both closed together. Once released, the first button cannot
            // take over again when the second is finally released.
            let mut s = open_menu();
            assert!(poll_back(&mut s, first | second));
            s.menu.swallow.as_mut().unwrap().deadline = Instant::now();
            assert!(poll_back(&mut s, second));
            assert!(poll_back(&mut s, first | second));
            assert!(!poll_back(&mut s, first));
        }
    }

    #[test]
    fn back_handoff_does_not_turn_leaving_a_list_into_a_second_navigation_press() {
        let mut s = open_menu();
        s.menu.to_page(ENGINE);
        act_on(&mut s, CONFIRM);
        assert!(s.menu.group.is_some());
        assert!(poll_back(&mut s, PAD_BACK));
        assert!(s.menu.open && s.menu.group.is_none());
        let mut ids = [0; BACK_PADS];
        ids[0] = 7;
        assert!(poll_with_pad_ids(&mut s, PAD_BACK, true, &[], ids));
        assert!(s.menu.open);
        assert!(poll_back(&mut s, PAD_BACK | BACK));
        assert!(poll_back(&mut s, BACK));
        assert!(s.menu.open);
        assert!(poll_back(&mut s, 0));
        assert!(poll_back(&mut s, BACK));
        assert!(!s.menu.open);
    }

    #[test]
    fn a_neutral_poll_releases_immediately_but_drift_and_unrelated_holds_are_bounded() {
        let mut s = open_menu();
        assert!(poll(&mut s, TOGGLE, true, &[0x79]));
        assert!(!poll(&mut s, 0, false, &[]));
        assert!(!poll(&mut s, 0, true, b"W"));

        // A trigger or mild drift contributes only to "anything". Larger
        // left-stick drift also contributes a menu direction.
        for (held, keys) in [(0, &[][..]), (UP, &[][..]), (0, &b"W"[..]), (BACK, &[0x1b][..])] {
            let mut s = open_menu();
            assert!(poll(&mut s, TOGGLE | held, true, &[0x79]));
            assert!(poll(&mut s, held, true, keys));
            s.menu.swallow.as_mut().unwrap().deadline = Instant::now();
            assert!(!poll(&mut s, held, true, keys));
            assert!(s.menu.swallow.is_none());
            assert!(!poll(&mut s, held, true, keys));
        }
    }

    #[test]
    fn reopening_cancels_the_previous_hold_and_a_new_back_press_is_not_the_old_one() {
        let mut s = open_menu();
        assert!(poll(&mut s, TOGGLE, true, &[0x79]));
        assert!(poll(&mut s, 0, true, &[]));
        assert!(poll(&mut s, TOGGLE, true, &[0x79]));
        assert!(s.menu.open && s.menu.swallow.is_none());
        assert!(poll(&mut s, 0, false, &[]));
        assert!(poll(&mut s, PAD_BACK, true, &[]));
        assert!(poll(&mut s, 0, true, &[]));
        s.menu.swallow.as_mut().unwrap().deadline = Instant::now();
        assert!(!poll(&mut s, PAD_BACK, true, &[]));
    }

    #[test]
    fn escape_cancels_even_when_confirm_releases_in_the_same_poll() {
        for confirm in [0, CONFIRM] {
            let mut s = open_menu();
            s.menu.rebind = Some(Rebind { control_idx: 0, wait_release: true, ignored: Vec::new() });
            assert!(poll(&mut s, CONFIRM, true, &[0x0d]));
            assert!(poll(&mut s, confirm | BACK, true, &[0x1b]));
            assert!(s.menu.open && s.menu.rebind.is_none());
            assert_eq!(s.menu.note.as_deref(), Some(tr("note.cancelled")));
            assert!(poll(&mut s, BACK, true, &[0x1b, b'K']));
            assert!(s.menu.open && s.menu.rebind.is_none());
        }
    }

    #[test]
    fn escape_beats_a_fresh_key_and_click_on_release_or_during_rebind() {
        use windows_sys::Win32::UI::WindowsAndMessaging::WM_LBUTTONDOWN;

        // The bindings store and mouse queue are process-wide. An empty file
        // loads built-in defaults. Block the atomic writer even on regression.
        const CHILD: &str = "LARP_TEST_REBIND_ESCAPE";
        let Some(root) = std::env::var_os(CHILD) else {
            let root = std::env::temp_dir().join(format!("larp-rebind-{}", std::process::id()));
            std::fs::create_dir(&root).unwrap();
            let path = root.join("bindings.ini");
            std::fs::File::create_new(&path).unwrap();
            let blocker = path.with_extension("ini.new");
            std::fs::create_dir(&blocker).unwrap();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap(), "--nocapture"])
                .env(CHILD, &root)
                .env("LARP_MNK", "1")
                .env("LARP_MNK_BINDINGS", &path)
                .env("LARP_DATA_DIR", &path)
                .output();
            std::fs::remove_dir(blocker).unwrap();
            std::fs::remove_file(path).unwrap();
            std::fs::remove_dir(root).unwrap();
            let output = output.unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed;"),
                "{stdout}{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        };
        let root = std::path::PathBuf::from(root);
        let path = root.join("bindings.ini");
        assert_eq!(root.parent(), Some(std::env::temp_dir().as_path()));
        assert_eq!(std::env::var_os("LARP_MNK_BINDINGS").as_deref(), Some(path.as_os_str()));
        assert!(path.is_file() && path.with_extension("ini.new").is_dir());
        assert_eq!(mnk::bindings_path(), Some(path));

        for (capturing, click) in [(false, false), (true, false), (true, true)] {
            let mut s = open_menu();
            s.menu.to_page(KEYBOARD);
            s.menu.cursor[KEYBOARD] = row_of(&s, |e| matches!(e, Entry::Group(_)));
            act_on(&mut s, CONFIRM);
            assert!(matches!(entries(&s)[0], Entry::Bind(0)));
            assert!(poll(&mut s, CONFIRM, true, &[0x0d, b'W']));
            assert!(s.menu.rebind.as_ref().unwrap().wait_release);
            if capturing {
                assert!(poll(&mut s, 0, true, b"W"));
                assert!(!s.menu.rebind.as_ref().unwrap().wait_release);
            }
            if click {
                assert_eq!(mnk::window_message(std::ptr::null_mut(), WM_LBUTTONDOWN, 0, 0), Some(0));
            }
            // K precedes Escape so ordinary first-key selection would try to save.
            assert!(poll(&mut s, BACK, true, &[b'W', b'K', 0x1b]));
            assert!(s.menu.open && s.menu.rebind.is_none());
            // A save attempt, including a failed one, reports a different note.
            assert_eq!(s.menu.note.as_deref(), Some(tr("note.cancelled")));
            assert_eq!(mnk::take_rebind_mouse_vk(), None);
            assert!(poll(&mut s, BACK, true, &[b'W', b'K', 0x1b]));
            assert!(s.menu.open);

            // Start another edit without releasing W or K. Neither key nor
            // the cancelled click may complete it, even after both keys lift.
            assert!(poll(&mut s, CONFIRM, true, &[0x0d, b'W', b'K']));
            assert!(poll(&mut s, 0, true, b"WK"));
            assert!(poll(&mut s, 0, true, b"WK"));
            assert!(poll(&mut s, 0, false, &[]));
            let rb = s.menu.rebind.as_mut().unwrap();
            assert!(!rb.wait_release);
            assert_eq!(rb.next_key(b"K"), Some(b'K'));
            assert!(poll(&mut s, BACK, true, &[0x1b]));
            assert_eq!(s.menu.note.as_deref(), Some(tr("note.cancelled")));
        }
    }

    #[test]
    fn rebind_ignores_preexisting_keys_and_f10_can_always_close() {
        let mut s = open_menu();
        s.menu.rebind = Some(Rebind { control_idx: 0, wait_release: true, ignored: Vec::new() });
        assert!(poll(&mut s, CONFIRM, true, &[0x0d, b'W']));
        assert!(poll(&mut s, 0, true, b"W"));
        let rb = s.menu.rebind.as_mut().unwrap();
        assert!(!rb.wait_release);
        assert_eq!(rb.next_key(b"W"), None);
        assert_eq!(rb.next_key(&[b'W', 0x10, b'K']), Some(b'K'));
        assert_eq!(rb.next_key(&[]), None);
        assert_eq!(rb.next_key(b"W"), Some(b'W'));
        // Escape cancels the rebind. A held Escape must not close the menu too.
        assert!(poll(&mut s, BACK, true, &[0x1b]));
        assert!(s.menu.open && s.menu.rebind.is_none());
        assert!(poll(&mut s, BACK, true, &[0x1b]));
        assert!(s.menu.open);
        assert!(poll(&mut s, BACK | TOGGLE, true, &[0x1b, 0x79]));
        assert!(!s.menu.open);
        for wait_release in [false, true] {
            let mut s = open_menu();
            s.menu.rebind = Some(Rebind { control_idx: 0, wait_release, ignored: Vec::new() });
            assert!(poll(&mut s, CONFIRM | TOGGLE, true, &[0x0d, 0x79]));
            assert!(!s.menu.open && s.menu.rebind.is_none());
            s.menu.swallow.as_mut().unwrap().deadline = Instant::now();
            assert!(poll(&mut s, TOGGLE, true, &[0x79]));
            assert!(!poll(&mut s, CONFIRM, true, &[0x0d]));
        }
    }

    #[test]
    fn reflection_quality_waits_for_restart_in_both_directions() {
        use crate::settings::{BLOCK_SIZE, applying, load};
        use std::sync::atomic::Ordering;

        // load and applying touch process-wide settings shared with other tests.
        const CHILD: &str = "LARP_TEST_REFLECTION_RESTART";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap(), "--nocapture"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed;"),
                "{stdout}{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }

        let root = std::env::temp_dir().join(format!("larp-reflections-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("settings.ini");
        std::fs::write(&path, "[untested]\nreflection_quality = default\n").unwrap();
        let apply = |title: i32| {
            let mut block = [0u8; BLOCK_SIZE];
            block[0x4c4..0x4c8].copy_from_slice(&title.to_le_bytes());
            // SAFETY: this test owns a complete, writable settings block.
            unsafe { applying(block.as_mut_ptr()) };
            i32::from_le_bytes(block[0x4c4..0x4c8].try_into().unwrap())
        };
        load(path.clone());
        assert_eq!(apply(0), 0);
        for (actions, saved, title, current, next) in [
            (&[LEFT][..], "ultra", 0, 0, 3),
            (&[RIGHT, RIGHT][..], "low", 1, 3, 0),
            (&[RESET][..], "default", 1, 0, 1),
        ] {
            {
                let mut guard = state();
                let s = guard.as_mut().unwrap();
                s.live = true;
                let o = go_to(s, "reflection_quality");
                for &action in actions {
                    act_on(s, action);
                }
                commit(s);
                let opt = &s.opts[o];
                assert!(matches!(opt.when(s.live), When::Start(_)) && waits(s, opt));
                assert_ne!(opt.wanted, opt.running);
                assert_eq!(opt.queued, None);
                assert!(!QUEUED.load(Ordering::Acquire));
            }
            assert_eq!(apply(title), current);
            assert_eq!(
                std::fs::read_to_string(&path).unwrap(),
                format!("[untested]\nreflection_quality = {saved}\n")
            );
            load(path.clone());
            assert_eq!(apply(1), next);
        }

        let mut guard = state();
        let s = guard.as_mut().unwrap();
        s.live = true;
        for (key, when) in [("mirror_quality", When::Reset), ("particle_quality", When::Now)] {
            let i = s.opts.iter().position(|o| o.def.key == key).unwrap();
            assert_eq!(s.opts[i].when(s.live), when);
            change(s, i, Some(1));
            assert_eq!(s.opts[i].queued, Some(Some(1)));
            assert!(QUEUED.swap(false, Ordering::AcqRel));
        }
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    /// Writes pictures of the menu for a look at it without the game:
    /// `LARP_MENU_PICTURES=<folder> cargo test -p larp-hle --lib menu_pictures -- --ignored`.
    #[test]
    #[ignore = "writes pictures"]
    fn menu_pictures() {
        let folder = std::path::PathBuf::from(std::env::var_os("LARP_MENU_PICTURES").unwrap());
        let mut s = menu_with_options();
        let save = |s: &State, name: &str| {
            let (w, h) = (1920u32, 1080u32);
            let pixels = larp_gpu::overlay::sheet::picture(&sheet(s), w, h).unwrap();
            let mut out = format!("P6 {w} {h} 255\n").into_bytes();
            out.extend(pixels.as_flattened());
            std::fs::write(folder.join(format!("{name}.ppm")), out).unwrap();
        };
        for page in 0..PAGES.len() {
            s.menu.to_page(page);
            s.menu.cursor[page] = 1;
            save(&s, &format!("{page}"));
        }
        act_on(&mut s, CONFIRM);
        save(&s, "list");
        s.menu.to_page(KEYBOARD);
        s.menu.cursor[KEYBOARD] = row_of(&s, |e| matches!(e, Entry::Group(_)));
        act_on(&mut s, CONFIRM);
        save(&s, "keys");
        let o = go_to(&mut s, "hdr");
        s.opts[o].wanted = Some(1);
        save(&s, "restart");
        speak();
        for (name, full) in [("f9", true), ("f9-small", false)] {
            let pixels = larp_gpu::overlay::perf::picture(full, 1920, 1080).unwrap();
            let mut out = b"P6 1920 1080 255\n".to_vec();
            out.extend(pixels.as_flattened());
            std::fs::write(folder.join(format!("{name}.ppm")), out).unwrap();
        }
    }
}
