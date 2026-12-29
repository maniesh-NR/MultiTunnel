//! Screen views: Status / Servers / Adapters / Routing / Settings / Logs +
//! nav rail.
//!
//! Functionality-level fidelity per the wave-2 contract (not pixel-perfect):
//! M3 rail with active pill, cards on tonal surfaces, filled/tonal/outlined/
//! text buttons, chips, switches, text fields, pick lists, checkboxes (S7
//! Adapters screen).

use iced::widget::{
    button, canvas, checkbox, column, combo_box, container, horizontal_space, image, mouse_area,
    pick_list, row, scrollable, slider, stack, text, text_input, toggler, vertical_space, Canvas,
};
use iced::{Length, Padding};
use mt_service::{CompressionState, CompressionStatus, ProfileView, ServiceState, ThemeMode};

use crate::app::{
    App, EditField, LatencyState, LocalPortKind, LogFilter, Message, RuleRow, Screen,
    TitleMenuItem, BOND_MODES, COMPRESSION_ALGORITHMS, COMPRESSION_MODES, LOG_LEVELS,
    MERGE_POLICIES, RATE_HISTORY_LEN, RULE_ACTIONS, RULE_KINDS, WEB_COMPANION_BACKEND_INFO,
};
use crate::graph::{RateGraph, RateGraphStyle};
use crate::theme as t3;
use crate::theme::{
    card_heading, error_text, help_icon, hint_text, metadata_text, primary_text, screen_title,
    secondary_text, section_heading, small_metadata_text, success_text, warning_text,
};
use crate::util;
use crate::Element;

#[test]
fn traffic_roles_follow_the_seed() {
    for seed in [0xff227766, 0xff881133] {
        for dark in [true, false] {
            let scheme = mt_m3::M3Palette::from_seed(seed).scheme(dark);
            assert_eq!(traffic(scheme).down, scheme.primary);
            assert_eq!(traffic(scheme).up, scheme.tertiary);
        }
    }
}
struct TrafficColors {
    down: mt_m3::M3Color,
    up: mt_m3::M3Color,
}
fn traffic(s: mt_m3::M3Scheme) -> TrafficColors {
    TrafficColors {
        down: s.primary,
        up: s.tertiary,
    }
}
fn compact(app: &App) -> bool {
    app.window_size
        .is_some_and(|z| z.width < 1000.0 || z.height < 680.0)
}
fn gutter(app: &App) -> u16 {
    match app.window_size.map_or(1080, |z| z.width as u32) {
        0..=999 => 12,
        1000..=1499 => 24,
        1500..=1999 => 36,
        _ => 48,
    }
}

// ---------------------------------------------------------------------------
// UI-07: Empty states
// ---------------------------------------------------------------------------

/// Configuration for an empty state illustration.
pub struct EmptyStateConfig {
    /// The icon or illustration to show (uses text glyph as placeholder).
    pub illustration: &'static str,
    /// Primary message explaining why the list is empty.
    pub title: &'static str,
    /// Optional actionable hint or next step for the user.
    pub hint: Option<&'static str>,
    /// Optional primary action button (label, message).
    pub action: Option<(&'static str, Message)>,
}

impl EmptyStateConfig {
    /// Creates a standard "no items" empty state.
    pub fn no_items(illustration: &'static str, title: &'static str) -> Self {
        Self {
            illustration,
            title,
            hint: None,
            action: None,
        }
    }

    /// Creates an empty state with a hint.
    pub fn with_hint(mut self, hint: &'static str) -> Self {
        self.hint = Some(hint);
        self
    }

    /// Creates an empty state with a primary action button.
    pub fn with_action(mut self, label: &'static str, msg: Message) -> Self {
        self.action = Some((label, msg));
        self
    }
}

/// Renders an empty state illustration with title, hint, and optional action.
pub fn empty_state(app: &App, config: EmptyStateConfig) -> Element<'_> {
    let s = app.theme.scheme;

    let mut col = column![
        text(config.illustration)
            .size(48.0)
            .color(s.on_surface_variant),
        vertical_space().height(Length::Fixed(16.0)),
        section_heading(app, config.title).width(Length::Fill),
    ]
    .spacing(8)
    .align_x(iced::Alignment::Center);

    if let Some(hint) = &config.hint {
        col = col.push(hint_text(app, *hint).width(Length::Fill));
    }

    if let Some((label, msg)) = &config.action {
        col = col.push(m3_button(label, true, ButtonKind::Filled, msg.clone(), app));
    }

    // Height is Shrink on purpose: every empty state lives inside a page
    // scrollable, and iced panics ("scrollable content must not fill its
    // vertical scrolling axis") when a child fills the scroll axis. The
    // 32 px padding keeps the block visually centered within its own size.
    container(col)
        .padding(32)
        .width(Length::Fill)
        .height(Length::Shrink)
        .align_x(iced::Alignment::Center)
        .align_y(iced::Alignment::Center)
        .into()
}

// ---------------------------------------------------------------------------
// UI-07: Predefined empty state configurations
// ---------------------------------------------------------------------------

/// Predefined empty state configurations for consistent UX across screens.
pub mod empty_states {
    use super::{EmptyStateConfig, Message};
    use crate::app::Screen;

    /// No adapters configured (Status screen - compact version).
    pub fn no_adapters_status() -> EmptyStateConfig {
        EmptyStateConfig::no_items("○", "No adapters configured")
            .with_hint("Add an adapter in the Adapters screen to begin tunneling")
    }

    /// No adapters configured (Adapters screen - full version).
    pub fn no_adapters() -> EmptyStateConfig {
        EmptyStateConfig::no_items("○", "No adapters configured")
            .with_hint("Add an adapter to start routing traffic through tunnels")
            .with_action("Add adapter", Message::Screen(Screen::Adapters))
    }

    /// No servers configured (Servers screen).
    pub fn no_servers() -> EmptyStateConfig {
        EmptyStateConfig::no_items("○", "No servers yet")
            .with_hint("Paste a share link or import a config to add a server")
            .with_action("Add server", Message::Screen(Screen::Servers))
    }

    /// No routing rules configured (Routing screen).
    pub fn no_rules() -> EmptyStateConfig {
        EmptyStateConfig::no_items("○", "No routing rules")
            .with_hint("All traffic falls through to the default action")
            .with_action("Add rule", Message::Screen(Screen::Routing))
    }

    /// No log events (Logs screen).
    pub fn no_logs() -> EmptyStateConfig {
        EmptyStateConfig::no_items("○", "Waiting for events")
            .with_hint("Log entries will appear here as tunnels connect and traffic flows")
    }

    /// No log events matching filter (Logs screen).
    pub fn no_logs_filtered() -> EmptyStateConfig {
        EmptyStateConfig::no_items("○", "No matching log lines")
            .with_hint("Adjust the log level filter to see more entries")
    }
}

// ---------------------------------------------------------------------------
// Shared scaffolding
// ---------------------------------------------------------------------------

/// The embedded 24×24 titlebar emblem (RGBA8; `scripts/make_logo_assets.py`).
const LOGO_24: &[u8] = include_bytes!("../../../assets/logo_24.rgba");

/// S15 (D25): the app-drawn title bar — the window runs with
/// `decorations: false`, so this strip IS the chrome. Chromium-style: the
/// strip sits on the page surface (no separator, it blends), the logo +
/// title live on the left, the window controls on the right, and every
/// non-button pixel drags the window (double-press maximizes).
pub fn titlebar(app: &App) -> Element<'_> {
    let s = app.theme.scheme;
    let ts = app.theme.ts;
    let logo = image(image::Handle::from_rgba(24, 24, LOGO_24.to_vec()))
        .width(Length::Fixed(20.0))
        .height(Length::Fixed(20.0));
    let title = text("MultiTunnel")
        .size(ts.title_m.size)
        .color(s.on_surface_variant);
    // S17: the release version rides next to the name — the same number
    // the release zip carries (workspace-inherited CARGO_PKG_VERSION).
    let version = metadata_text(
        app,
        if compact(app) {
            String::new()
        } else {
            format!("v{}", crate::app::app_version())
        },
    );
    let identity = row![logo, title]
        .spacing(10)
        .align_y(iced::Alignment::Center);
    let identity = row![identity, version]
        .spacing(6)
        .align_y(iced::Alignment::Center);
    // S17: live global rates on the strip's right, just before the window
    // controls — the same 1 s throughput sample the tray tooltip reports
    // (down in primary, up in tertiary; zeros before the first sample).
    let (up_bps, down_bps) = app.throughput.unwrap_or((0, 0));
    let speeds = row![
        text(format!("↓ {}", util::fmt_bps(down_bps)))
            .size(ts.label_m.size)
            .color(traffic(s).down),
        text(format!("↑ {}", util::fmt_bps(up_bps)))
            .size(ts.label_m.size)
            .color(traffic(s).up),
    ]
    .spacing(if compact(app) { 6.0 } else { 10.0 })
    .align_y(iced::Alignment::Center);
    // E85: ONE row (identity · spacer · speeds · controls) inside the
    // drag area. The previous two-row structure (a Fill-width drag area
    // beside a fixed controls row) measured the Fill segment at full
    // window width and pushed the controls — and, via the root column,
    // every screen beneath — off the right edge. Buttons still capture
    // their own presses first (child-before-parent, as the title menu
    // overlay relies on), so control clicks never start a drag.
    let ctl_pad = if compact(app) { 10.0 } else { 14.0 };
    let make_ctl = |label: &str, msg: Message| {
        button(text(label.to_string()).size(ts.headline_s.size))
            .style(t3::text_button(s))
            .padding(Padding::new(0.0).left(ctl_pad).right(ctl_pad))
            .height(Length::Fill)
            .on_press(msg)
    };
    let max_glyph = if app.window_maximized { "▣" } else { "□" };
    let controls = row![
        make_ctl("—", Message::TitleMinimize),
        make_ctl(max_glyph, Message::TitleMaximize),
        make_ctl("×", Message::TitleClose),
    ]
    .height(Length::Fill);
    // The whole strip (minus the buttons — inner widgets capture first)
    // drags the window; a fast second press maximizes; a RIGHT press
    // opens the window menu (S16). The speeds cluster is plain text —
    // it drags like the rest of the strip.
    let strip = row![
        identity,
        horizontal_space().width(Length::Fill),
        speeds,
        controls,
    ]
    .align_y(iced::Alignment::Center)
    .width(Length::Fill)
    .height(Length::Fill);
    let drag = mouse_area(
        container(strip)
            .width(Length::Fill)
            .height(Length::Fill)
            // S16: the identity row is Shrink-height; without this it sat
            // flush at the strip's TOP (hidden with the old opaque emblem
            // tile, obvious with the transparent one).
            .align_y(iced::Alignment::Center)
            .padding(Padding::new(0.0).left(14.0).right(12.0)),
    )
    .on_press(Message::TitleDrag)
    .on_right_press(Message::TitleContext);
    container(drag)
        .height(Length::Fixed(40.0))
        .width(Length::Fill)
        .into()
}

/// S16 (D26): the titlebar right-click window menu as a full-window
/// overlay layer (rendered on top of the app via `iced::widget::stack`).
///
/// The layer is a full-size mouse_area: a click ANYWHERE closes the menu
/// — except on the menu rows themselves, whose buttons capture the
/// release first (child-before-parent event order in `mouse_area`), so
/// the picked action fires exactly once. `on_release` (not `on_press`)
/// gives native click semantics and avoids the press-outside/release-
/// inside half-click dismissing.
pub fn title_menu_overlay(app: &App) -> Element<'_> {
    let s = app.theme.scheme;
    let ts = app.theme.ts;
    let (mw, _) = App::menu_bounds();
    let anchor = app
        .title_menu
        .expect("overlay rendered only while the menu is open");
    let on_top = app.settings.always_on_top;

    let check = |on: bool| -> Element<'_> {
        text(if on { "✓ " } else { "   " }.to_string())
            .size(ts.body_m.size)
            .color(s.primary)
            .into()
    };
    // Local helpers with EXPLICIT lifetimes: the returned element borrows
    // the glyph (and nothing else — labels are copied into owned text).
    fn item<'a>(
        glyph: Element<'a>,
        label: &str,
        msg: Message,
        s: mt_m3::M3Scheme,
        ts: &mt_m3::M3TypeScale,
    ) -> Element<'a> {
        button(
            row![glyph, text(label.to_string()).size(ts.body_m.size)]
                .spacing(6)
                .align_y(iced::Alignment::Center),
        )
        .width(Length::Fill)
        .style(t3::menu_item(s))
        .padding(Padding::new(6.0).left(10.0).right(10.0))
        .on_press(msg)
        .into()
    }
    fn rule<'a>(s: mt_m3::M3Scheme) -> Element<'a> {
        container(horizontal_space().width(Length::Fill))
            .height(Length::Fixed(1.0))
            .width(Length::Fill)
            .style(t3::menu_rule(s))
            .into()
    }
    let max_label = if app.window_maximized {
        "Restore"
    } else {
        "Maximize"
    };
    let menu = column![
        item(
            check(on_top),
            "Always on top",
            Message::TitleMenu(TitleMenuItem::AlwaysOnTop),
            s,
            &ts,
        ),
        rule(s),
        item(
            check(false),
            "Minimize",
            Message::TitleMenu(TitleMenuItem::Minimize),
            s,
            &ts,
        ),
        item(
            check(false),
            max_label,
            Message::TitleMenu(TitleMenuItem::Maximize),
            s,
            &ts,
        ),
        rule(s),
        item(
            check(false),
            "Close",
            Message::TitleMenu(TitleMenuItem::Close),
            s,
            &ts,
        ),
    ]
    .spacing(2)
    .padding(Padding::new(6.0))
    .width(Length::Fixed(mw));

    // Position at the clamped anchor via container padding (top/left).
    let card = container(menu)
        .style(t3::menu_card(s))
        .width(Length::Fixed(mw))
        .height(Length::Shrink);
    let positioned = container(card)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding::new(0.0).top(anchor.y).left(anchor.x));
    mouse_area(positioned)
        .on_release(Message::TitleContextDismiss)
        .into()
}

/// The left M3 navigation rail with the active pill indicator.
pub fn nav_rail(app: &App) -> Element<'_> {
    let s = app.theme.scheme;
    let ts = app.theme.ts;
    let mut rail = column![].spacing(6).padding(Padding::new(10.0));
    for scr in Screen::ALL {
        let active = app.screen == scr;
        let btn = button(text(scr.label()).size(ts.label_m.size))
            .style(t3::rail_button(active, s))
            .padding(Padding::new(10.0).left(8.0).right(8.0))
            .width(Length::Fixed(if compact(app) { 82.0 } else { 96.0 }))
            .on_press(Message::Screen(scr));
        rail = rail.push(btn);
    }
    container(rail)
        .style(t3::card(s, s.surface_container_low))
        .width(Length::Fixed(if compact(app) { 104.0 } else { 120.0 }))
        .height(Length::Fill)
        .into()
}

/// Screen scaffold WITHOUT its own scrollable (Status): the body owns
/// Fill heights — a fixed connection frame on top and a page scrollable
/// below it (S13). The graph canvas must scale with the window, so it
/// cannot live inside a scrollable (D19 §3).
fn scaffold_fixed<'a>(app: &'a App, title: &'a str, body: Element<'a>) -> Element<'a> {
    let inner = column![screen_title(app, title), body,]
        .spacing(16)
        .width(Length::Fill)
        .height(Length::Fill);
    let content = container(inner)
        .padding(gutter(app))
        .width(Length::Fill)
        .height(Length::Fill);
    container(content)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// Screen scaffold: headline + body column, scrollable.
fn scaffold<'a>(app: &'a App, title: &'a str, body: Element<'a>) -> Element<'a> {
    let inner = column![screen_title(app, title), body,]
        .spacing(16)
        .width(Length::Fill);
    let content = container(inner).padding(gutter(app)).width(Length::Fill);
    let viewport = scrollable(container(content).width(Length::Fill))
        .width(Length::Fill)
        .height(Length::Fill);
    #[cfg(feature = "mock")]
    let viewport = if app.flags.mock_diagnostics && app.screen == Screen::Settings {
        viewport.on_scroll(|view| Message::MockSettingsScrolled(view.absolute_offset().y))
    } else {
        viewport
    };
    viewport.into()
}

/// A color at reduced opacity (graph fills / grid).
fn translucent(mut c: iced::Color, a: f32) -> iced::Color {
    c.a = a;
    c
}

/// A chip: small rounded container with a label.
fn chip<'a>(
    label: impl Into<String>,
    app: &'a App,
    bg: mt_m3::M3Color,
    fg: mt_m3::M3Color,
) -> Element<'a> {
    container(text(label.into()).size(app.theme.ts.label_m.size).color(fg))
        .padding(Padding::new(4.0).left(10.0).right(10.0))
        .style(t3::chip(app.theme.scheme, bg))
        .into()
}

/// Filled / tonal / outlined / text button shorthand.
fn m3_button<'a>(
    label: &str,
    enabled: bool,
    kind: ButtonKind,
    on_press: Message,
    app: &App,
) -> Element<'a> {
    let s = app.theme.scheme;
    let base = text(label.to_string()).size(app.theme.ts.label_l.size);
    let mut b = button(base).padding(Padding::new(8.0).left(16.0).right(16.0));
    b = match kind {
        ButtonKind::Filled => b.style(t3::filled_button(s)),
        ButtonKind::Tonal => b.style(t3::tonal_button(s)),
        ButtonKind::Outlined => b.style(t3::outlined_button(s)),
        ButtonKind::Text => b.style(t3::text_button(s)),
        ButtonKind::ErrorText => b.style(t3::error_text_button(s)),
    };
    if enabled {
        b.on_press(on_press).into()
    } else {
        b.into()
    }
}

#[derive(Debug, Clone, Copy)]
enum ButtonKind {
    Filled,
    Tonal,
    Outlined,
    Text,
    ErrorText,
}

// ---------------------------------------------------------------------------
// Status
// ---------------------------------------------------------------------------

/// Dedicated Status presentation for the standalone, disconnected empty fixture.
pub(crate) fn status_empty_state(
    app: &App,
    snapshot: Option<&mt_service::StatusSnapshot>,
) -> Option<EmptyStateConfig> {
    (app.flags.fixture == crate::Fixture::NoAdapters
        && app.adapters.is_empty()
        && app.settings.bonded_adapters.is_empty()
        && snapshot.is_some_and(|status| {
            status.state == ServiceState::Disconnected && status.links.is_empty()
        }))
    .then(|| {
        EmptyStateConfig::no_items("○", "No network adapters available")
            .with_hint("Connect a network adapter, then open Adapters to refresh the list.")
            .with_action("Open Adapters", Message::Screen(Screen::Adapters))
    })
}

/// E72: human label for a bond DECLINE/legacy reason code (mirrors the
/// mt-bond `REASON_*` wire constants 1–4).
fn compression_reason_label(reason: u8) -> String {
    match reason {
        1 => "server permission is off (mt-merge-server --compression)".to_string(),
        2 => "no common codec with the server".to_string(),
        3 => "server negotiation version mismatch".to_string(),
        4 => "legacy server without compression support".to_string(),
        other => format!("unsupported by the server (reason {other})"),
    }
}

/// E72: one honest negotiated-state line shared by the Settings block
/// and the Status card. Never claims OFF while compression is active.
fn compression_negotiated_line(bond_mode: &str, status: &CompressionStatus) -> String {
    match status.state {
        CompressionState::Off => {
            if bond_mode == "stream" {
                "off — not negotiated on this bond".to_string()
            } else {
                "inactive — compression applies to stream bonding only".to_string()
            }
        }
        CompressionState::Pending => "negotiating with the server…".to_string(),
        CompressionState::Active => format!(
            "active: {} level {}{}",
            status.codec.as_deref().unwrap_or("?"),
            status
                .level
                .map_or_else(|| "?".to_string(), |l| l.to_string()),
            if status.adaptive {
                " · adaptive"
            } else {
                " · manual"
            }
        ),
        CompressionState::Unsupported => {
            format!(
                "unsupported: {}",
                compression_reason_label(status.reason.unwrap_or(0))
            )
        }
    }
}

/// E72: signed byte-saving rendering (a negative saving is shown, never
/// hidden — stored bypass should keep it at most the 1-byte tag).
fn fmt_saved_bytes(saved: i64) -> String {
    if saved >= 0 {
        util::fmt_bytes(saved as u64)
    } else {
        format!("-{}", util::fmt_bytes(saved.unsigned_abs()))
    }
}

/// E72: strength-band label for the 0–100 slider (bands mirror the
/// codec ladders; the top band selects the operating cap, never a
/// codec maximum).
fn compression_strength_band(value: u8) -> &'static str {
    match value.min(100) {
        0..=24 => "fastest",
        25..=44 => "balanced",
        45..=64 => "strong",
        _ => "strongest (operating cap)",
    }
}

/// E72: one direction column of the Status compression card.
fn compression_direction_column<'a>(
    app: &'a App,
    title: &'a str,
    d: &mt_service::CompressionDirectionStats,
) -> Element<'a> {
    let saved = d.bytes_saved();
    let pct = if d.original_bytes == 0 {
        0.0
    } else {
        100.0 * saved as f64 / d.original_bytes as f64
    };
    column![
        metadata_text(app, title).color(if title == "Upload" {
            traffic(app.theme.scheme).up
        } else {
            traffic(app.theme.scheme).down
        }),
        secondary_text(
            app,
            format!(
                "original {} · encoded {} (+{} metadata)",
                util::fmt_bytes(d.original_bytes),
                util::fmt_bytes(d.encoded_bytes),
                util::fmt_bytes(d.metadata_bytes)
            )
        ),
        secondary_text(app, format!("saved {} ({pct:.1}%)", fmt_saved_bytes(saved))),
        secondary_text(
            app,
            format!(
                "compressed {}/{} blocks · stored {}",
                d.compressed_blocks, d.blocks, d.stored_blocks
            )
        ),
        secondary_text(
            app,
            format!(
                "bypass small/incompressible/cpu {}/{}/{}",
                d.bypass_too_small, d.bypass_incompressible, d.bypass_cpu
            )
        ),
        secondary_text(
            app,
            format!("encode {} µs · decode {} µs", d.comp_us, d.decomp_us)
        ),
    ]
    .spacing(4)
    .width(Length::Fill)
    .into()
}

/// Status screen (S9 / D19, D22, S13): ONE connection frame on top —
/// tunnel state text, the connect toggle and the server picker stacked
/// in a fixed-width left column, with the global bandwidth graph filling
/// all remaining frame space — and, below it, ONE page scrollable owning
/// everything else: the exit-probe card, the tunnel links, and the
/// per-adapter rows (press an adapter's name to expand its own traffic
/// graph). The wheel therefore scrolls EVERYTHING under the connection
/// frame (S13: the old inner-scrollable bottom card capped the visible
/// adapter rows at the space left after three stacked cards).
pub fn status(app: &App) -> Element<'_> {
    use mt_service::RecoveryPhase;

    let s = app.theme.scheme;
    let recovery = app.status.as_ref().map(|snapshot| &snapshot.recovery);
    if let Some(config) = status_empty_state(app, app.status.as_ref())
        .filter(|_| recovery.is_none_or(|view| view.phase == RecoveryPhase::Idle))
    {
        let card = container(empty_state(app, config))
            .style(t3::card(s, s.surface_container_low))
            .width(Length::Fill)
            .max_width(560);
        let body = container(card)
            .width(Length::Fill)
            .align_x(iced::Alignment::Center);
        return scaffold(app, "Status", body.into());
    }

    let ts = app.theme.ts;

    let (state, state_bg, state_fg) = match app.status.as_ref().map(|x| x.state) {
        Some(ServiceState::Connected)
            if app.status.as_ref().is_some_and(|view| {
                !view.links.is_empty() && view.links.iter().all(|link| !link.ok)
            }) =>
        {
            (
                "Recovering links",
                s.secondary_container,
                s.on_secondary_container,
            )
        }
        Some(ServiceState::Connected)
            if app
                .status
                .as_ref()
                .is_some_and(|view| view.links.iter().any(|link| !link.ok)) =>
        {
            ("Degraded", s.secondary_container, s.on_secondary_container)
        }
        Some(ServiceState::Connected) => ("Connected", s.primary_container, s.on_primary_container),
        Some(ServiceState::Connecting) => (
            "Connecting…",
            s.secondary_container,
            s.on_secondary_container,
        ),
        Some(ServiceState::Failed) => ("Failed", s.error_container, s.on_error_container),
        _ => (
            "Disconnected",
            s.surface_container_high,
            s.on_surface_variant,
        ),
    };

    let snap = app.status.clone();
    let profile_line = snap
        .as_ref()
        .and_then(|x| x.active_profile.clone())
        .map_or_else(
            || "no active server".to_string(),
            |p| format!("via {}", util::short(&p, 32)),
        );
    let meta_line = snap.as_ref().map_or_else(String::new, |x| {
        let since = x.up_since.clone().unwrap_or_else(|| "—".into());
        format!("up since {since}   ·   restarts: {}", x.restarts)
    });

    // --- server picker (D19 §2) -------------------------------------------
    let active_tag = snap
        .as_ref()
        .and_then(|x| x.active_profile.clone())
        .unwrap_or_default();
    let tags: Vec<String> = app.profiles.iter().map(|p| p.tag.clone()).collect();
    let selected = tags.iter().find(|t| **t == active_tag).cloned();
    let picker = pick_list(tags.clone(), selected, |t: String| {
        Message::StatusServerPicked(t)
    })
    .width(Length::Fill)
    .padding(6)
    .style(t3::pick_list_style(s))
    .menu_style(t3::menu_style(s));
    let picker_label = if tags.is_empty() {
        "no servers — add one on the Servers tab".to_string()
    } else if active_tag.is_empty() {
        "pick a server".to_string()
    } else {
        String::new()
    };

    // --- connection frame, left column (S13): state text, connect
    // toggle and server picker STACKED in a fixed-width column. The old
    // layout parked the toggle and the picker at opposite ends of a
    // Fill row — a wide dead gap between them — and kept the graph in
    // its own card below; the graph now takes that free space instead.
    let connect_label = match app.status.as_ref().map(|snapshot| snapshot.state) {
        Some(ServiceState::Connected) => "disconnect",
        Some(ServiceState::Connecting) => "cancel connection",
        _ => "connect",
    };
    // E85 responsive frame: below 1100 logical px the graph stacks under
    // the controls instead of squeezing beside them. Widths stay
    // layout-driven (Fill) so this adapts to the real layout viewport at
    // any DPI/scale factor; the parent chain (root row, scaffolds, head
    // column) is all explicitly Fill-bounded.
    let win_w = app.window_size.map_or(1080.0, |z| z.width);
    let narrow_frame = win_w < 1100.0;
    let left_w = if narrow_frame {
        Length::Fill
    } else {
        Length::Fixed(STATUS_FRAME_LEFT_WIDTH)
    };
    let mut left_col = column![
        metadata_text(app, "Tunnel state"),
        text(state).size(ts.headline_m.size).color(state_fg),
        primary_text(app, profile_line.as_str()).width(Length::Fill),
        secondary_text(app, meta_line.as_str()).width(Length::Fill),
        vertical_space().height(Length::Fixed(8.0)),
        toggler(app.is_connected())
            .size(36.0)
            .label(connect_label)
            .on_toggle(Message::ConnectToggle)
            .style(t3::switch(s)),
    ]
    .spacing(6)
    .width(left_w);
    if !picker_label.is_empty() {
        left_col = left_col.push(secondary_text(app, picker_label.as_str()));
    }
    left_col = left_col.push(picker);

    // --- bandwidth graph (D19 §1, D20 fix + legend) ------------------------
    let graph = RateGraph {
        samples: app.rate_history.iter().copied().collect(),
        style: RateGraphStyle {
            down_stroke: t3::col(traffic(s).down),
            down_fill: translucent(t3::col(traffic(s).down), 0.30),
            up_stroke: t3::col(traffic(s).up),
            up_fill: translucent(t3::col(traffic(s).up), 0.30),
            grid: translucent(t3::col(s.on_surface_variant), 0.35),
            label: t3::col(s.on_surface_variant),
        },
        font_size: ts.label_s.size,
        legend: true,
    }
    .canvas();

    let connected = app.is_connected();
    let graph_inner: Element<'_> = if connected {
        graph.into()
    } else {
        column![
            hint_text(app, "connect to see live bandwidth"),
            vertical_space().height(Length::Fill),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    };
    // S13: the graph panel lives INSIDE the connection frame and fills
    // all remaining frame space. D22's stable-container rule holds: the
    // height stays FIXED and nothing that can grow (exit probe result,
    // links, adapter rows) lives inside the frame any more — they all
    // scroll in the page scrollable below it. The canvas Fill-scales
    // with the window WIDTH.
    let graph_panel = container(graph_inner)
        .padding(8)
        .style(t3::card(s, s.surface_container_lowest))
        .width(Length::Fill)
        .height(Length::Fixed(
            app.window_size.map_or(STATUS_GRAPH_HEIGHT, |z| {
                (z.height / 3.0).clamp(170.0, 420.0)
            }),
        ));
    let _ = util::fmt_bps; // rate labels live in graph.rs; kept for chips/tests

    // --- merged exit & speed panel (S21 ask p; S22 two-column split) ---------
    // The two separate cards each carried a title + subtitle + button +
    // result rows with lots of air between them; ONE panel shares the
    // header and puts both triggers side by side. S22: the results are
    // split into TWO columns — ALL exit-ip outputs on the LEFT side, ALL
    // speed-test outputs on the RIGHT side (user wording, verbatim).
    // Pure view change inside the page scrollable (D24: nothing growable
    // in the frame).
    let has_active = app.profiles.iter().any(|p| p.active);
    // Both triggers live in ONE row (S21 merged panel). Explicit Element
    // annotations: the two branches build different widget types and the
    // row needs a single erased type.
    let exit_ctl: Element = if app.exit_probing {
        container(
            text("probing…")
                .size(ts.body_m.size)
                .color(s.on_surface_variant),
        )
        .width(Length::Fill)
        .into()
    } else {
        container(m3_button(
            "Check exit IP",
            has_active && !app.speed_testing && !app.speed_up_testing,
            ButtonKind::Tonal,
            Message::ExitProbe,
            app,
        ))
        .width(Length::Fill)
        .into()
    };
    let speed_ctl: Element = if app.speed_testing {
        container(
            text("testing… (up to 30 s)")
                .size(ts.body_m.size)
                .color(s.on_surface_variant),
        )
        .width(Length::Fill)
        .into()
    } else {
        container(m3_button(
            "Run speed test",
            has_active && !app.exit_probing && !app.speed_up_testing,
            ButtonKind::Tonal,
            Message::SpeedTest,
            app,
        ))
        .width(Length::Fill)
        .into()
    };
    let mut diag_col = column![
        section_heading(app, "Exit & speed"),
        secondary_text(
            app,
            if has_active {
                "check which IP the internet sees and measure the download and upload rates — \
             the live tunnel when connected, a temporary probe tunnel otherwise (setup \
             is excluded from the rates)"
            } else {
                "check which IP the internet sees and measure the download and upload rates — \
             pick an active server first"
            }
        )
        .width(Length::Fill),
    ]
    .spacing(6)
    .push(
        row![exit_ctl, speed_ctl]
            .spacing(12)
            .align_y(iced::Alignment::Center),
    );
    // S22 two-column split: ALL exit-ip outputs on the LEFT side, ALL
    // speed-test outputs on the RIGHT side (user wording, verbatim).
    // Each column: small heading, stacked result rows, quiet placeholder
    // while idle.
    let mut exit_out = column![metadata_text(app, "Exit IP")].spacing(6);
    if let Some(res) = &app.exit {
        match res {
            Ok(info) => {
                let (verdict, vbg, vfg) = if info.direct_exit {
                    (
                        format!(
                            "single hop — the exit IS your server ({})",
                            util::short(&info.server_endpoint, 36)
                        ),
                        s.tertiary_container,
                        s.on_tertiary_container,
                    )
                } else {
                    (
                        format!(
                            "extra egress hop — the exit differs from your server ({}); the server's own outbound (e.g. a VPN on the VM) is the exit",
                            util::short(&info.server_endpoint, 36)
                        ),
                        s.error_container,
                        s.on_error_container,
                    )
                };
                let route = if info.via_temp_tunnel {
                    chip(
                        "temporary probe tunnel",
                        app,
                        s.surface_container_high,
                        s.on_surface_variant,
                    )
                } else {
                    chip(
                        "live tunnel",
                        app,
                        s.tertiary_container,
                        s.on_tertiary_container,
                    )
                };
                exit_out = exit_out
                    .push(primary_text(app, info.exit_ip.clone()).width(Length::Fill))
                    .push(route)
                    .push(
                        secondary_text(
                            app,
                            format!("{} · {} · {}", info.country, info.city, info.isp),
                        )
                        .width(Length::Fill),
                    )
                    .push(
                        container(
                            text(verdict)
                                .size(ts.body_s.size)
                                .color(vfg)
                                .width(Length::Fill),
                        )
                        .padding(10)
                        .style(t3::card(s, vbg))
                        .width(Length::Fill),
                    );
            }
            Err(e) => {
                exit_out = exit_out
                    .push(error_text(app, format!("exit probe failed: {e}")).width(Length::Fill));
            }
        }
    } else {
        exit_out = exit_out
            .push(secondary_text(app, "no result yet — check the exit IP").width(Length::Fill));
    }
    let mut speed_out = column![metadata_text(app, "Speed test")].spacing(6);
    if let Some(res) = &app.speed {
        match res {
            Ok(info) => {
                let route = if info.via_temp_tunnel {
                    chip(
                        "temporary probe tunnel",
                        app,
                        s.surface_container_high,
                        s.on_surface_variant,
                    )
                } else {
                    chip(
                        "live tunnel",
                        app,
                        s.tertiary_container,
                        s.on_tertiary_container,
                    )
                };
                speed_out = speed_out
                    .push(
                        row![
                            text(format!("↓ {:.1} Mbps", info.mbps))
                                .size(ts.headline_s.size)
                                .color(traffic(s).down),
                            horizontal_space().width(Length::Fill),
                            route,
                        ]
                        .spacing(8)
                        .align_y(iced::Alignment::Center),
                    )
                    .push(
                        text(format!(
                            "{:.1} MB in {:.1} s · {}",
                            info.mbytes,
                            info.seconds,
                            util::short(&info.profile_tag, 24)
                        ))
                        .size(ts.label_m.size)
                        .color(s.on_surface_variant)
                        .width(Length::Fill),
                    )
                    .push(
                        metadata_text(app, "measures the download path through this server; the engine's per-adapter graphs show the live spread while connected")
                            .width(Length::Fill),
                    );
            }
            Err(e) => {
                speed_out = speed_out
                    .push(error_text(app, format!("speed test failed: {e}")).width(Length::Fill));
            }
        }
    } else {
        speed_out = speed_out
            .push(secondary_text(app, "no result yet — run the speed test").width(Length::Fill));
    }
    // S22: the upload button appears ONLY after the download test has
    // concluded (user wording, verbatim) and lives in the RIGHT column
    // under the download result.
    if app.speed.is_some() && !app.speed_testing {
        let upload_ctl: Element = if app.speed_up_testing {
            text("testing upload… (up to 30 s)")
                .size(ts.body_m.size)
                .color(s.on_surface_variant)
                .into()
        } else {
            m3_button(
                "Test upload speed",
                has_active && !app.exit_probing && !app.speed_testing,
                ButtonKind::Tonal,
                Message::SpeedTestUpload,
                app,
            )
        };
        speed_out = speed_out.push(upload_ctl);
        if let Some(res) = &app.speed_up {
            match res {
                Ok(info) => {
                    let route = if info.via_temp_tunnel {
                        chip(
                            "temporary probe tunnel",
                            app,
                            s.surface_container_high,
                            s.on_surface_variant,
                        )
                    } else {
                        chip(
                            "live tunnel",
                            app,
                            s.tertiary_container,
                            s.on_tertiary_container,
                        )
                    };
                    speed_out = speed_out
                        .push(
                            row![
                                text(format!("↑ {:.1} Mbps", info.mbps))
                                    .size(ts.headline_s.size)
                                    .color(traffic(s).up),
                                horizontal_space().width(Length::Fill),
                                route,
                            ]
                            .spacing(8)
                            .align_y(iced::Alignment::Center),
                        )
                        .push(
                            text(format!(
                                "{:.1} MB sent in {:.1} s · {}",
                                info.mbytes,
                                info.seconds,
                                util::short(&info.profile_tag, 24)
                            ))
                            .size(ts.label_m.size)
                            .color(s.on_surface_variant)
                            .width(Length::Fill),
                        );
                }
                Err(e) => {
                    speed_out = speed_out.push(
                        error_text(app, format!("upload test failed: {e}")).width(Length::Fill),
                    );
                }
            }
        }
    }
    diag_col = diag_col
        .push(row![exit_out.width(Length::Fill), speed_out.width(Length::Fill)].spacing(16));
    let diag_card = container(diag_col.spacing(8).padding(16))
        .style(t3::card(s, s.surface_container_low))
        .width(Length::Fill);

    // E72: tunnel-compression telemetry card (dedicated card; renders
    // sane while Off/disconnected — the smoke gate builds this view).
    // Counters are the CLIENT bond's totals (the daemon has no query
    // surface in v1) and are labelled as such.
    let comp_status = snap
        .as_ref()
        .map(|x| x.compression.clone())
        .unwrap_or_default();
    let comp_state_line = compression_negotiated_line(&app.settings.bond_mode, &comp_status);
    let compression_card = container(
        column![
            section_heading(app, "Tunnel compression"),
            match comp_status.state {
                CompressionState::Active => success_text(app, comp_state_line.clone()),
                CompressionState::Unsupported => error_text(app, comp_state_line.clone()),
                _ => secondary_text(app, comp_state_line.clone()),
            }
            .width(Length::Fill),
            secondary_text(
                app,
                "client bond counters — upload is what this client sends, \
                 download is what it receives (counted once per block; \
                 retransmits are not double-counted)"
            )
            .width(Length::Fill),
            row![
                compression_direction_column(app, "Upload", &comp_status.upload),
                compression_direction_column(app, "Download", &comp_status.download),
            ]
            .spacing(16),
        ]
        .spacing(8)
        .padding(16),
    )
    .style(t3::card(s, s.surface_container_low))
    .width(Length::Fill);

    // --- links (scrollable) -------------------------------------------------
    let mut links_col = column![].spacing(8);
    match snap.as_ref().map(|x| x.links.as_slice()) {
        Some([]) => {
            links_col = links_col.push(
                text("no links — connect to populate")
                    .size(ts.body_m.size)
                    .color(s.on_surface_variant),
            );
        }
        Some(links) => {
            for l in links {
                let dot = if l.ok { "●" } else { "○" };
                let dot_color = if l.ok { s.tertiary } else { s.error };
                let latency = l
                    .latency_ms
                    .map_or_else(|| "— ms".to_string(), util::fmt_ms);
                let ewma = l
                    .ewma_ms
                    .map_or_else(|| "—".to_string(), |v| format!("{v:.0} ms"));
                let identity = row![
                    text(dot.to_string()).size(ts.title_m.size).color(dot_color),
                    primary_text(app, util::short(&l.name, 32)),
                    horizontal_space().width(Length::Fill),
                ]
                .spacing(8)
                .align_y(iced::Alignment::Center);
                let measurements = row![
                    chip(
                        &latency,
                        app,
                        s.secondary_container,
                        s.on_secondary_container
                    ),
                    chip(
                        format!("ewma {ewma}"),
                        app,
                        s.surface_container_high,
                        s.on_surface_variant
                    ),
                ]
                .spacing(8)
                .align_y(iced::Alignment::Center);
                let traffic = row![
                    chip(
                        format!("up {}", util::fmt_bytes(l.bytes_up)),
                        app,
                        s.surface_container_high,
                        s.on_surface_variant
                    ),
                    chip(
                        format!("down {}", util::fmt_bytes(l.bytes_down)),
                        app,
                        s.surface_container_high,
                        s.on_surface_variant
                    ),
                ]
                .spacing(8)
                .align_y(iced::Alignment::Center);
                let mut link_details = column![identity].spacing(6);
                if l.quarantined {
                    link_details = link_details.push(chip(
                        "quarantined",
                        app,
                        s.error_container,
                        s.on_error_container,
                    ));
                }
                // E91 Phase H: a down link explains itself (typed engine
                // hint) instead of failing silently; healthy links and
                // the aggregate Degraded state stay unchanged.
                if !l.ok {
                    let explanation = l
                        .hint
                        .as_deref()
                        .unwrap_or("Link down — automatic recovery in progress");
                    link_details = link_details.push(
                        text(explanation.to_string())
                            .size(ts.body_s.size)
                            .color(s.error),
                    );
                }
                link_details = link_details.push(measurements).push(traffic);
                let link_card = container(link_details)
                    .padding(14)
                    .style(t3::card(s, s.surface_container_low))
                    .width(Length::Fill);
                let mut link_view = column![link_card].spacing(4);
                if let Some(adapter) = &l.adapter_name {
                    link_view = link_view.push(
                        row![
                            metadata_text(app, "via"),
                            text(adapter.clone())
                                .size(ts.label_m.size)
                                .color(s.on_surface)
                                .width(Length::Fill),
                        ]
                        .spacing(6)
                        .align_y(iced::Alignment::Center),
                    );
                }
                links_col = links_col.push(link_view);
            }
        }
        None => {
            links_col = links_col.push(
                text("loading status…")
                    .size(ts.body_m.size)
                    .color(s.on_surface_variant),
            );
        }
    }
    // NOTE: scrollable content must NOT fill the scroll axis (iced
    // layout rule) — the inner column shrinks to its content; the page
    // scrollable itself owns the Fill height.
    //
    // S13: the Links + Adapters card is content-sized now — it lives in
    // the PAGE scrollable together with the exit card, so the wheel
    // scrolls everything below the connection frame and no adapter is
    // stuck behind a short inner viewport.
    let mut bottom_col = column![].spacing(4).width(Length::Fill);
    bottom_col = bottom_col.push(
        text("Links")
            .size(ts.title_s.size)
            .color(s.on_surface_variant),
    );
    bottom_col = bottom_col.push(links_col);
    bottom_col = bottom_col.push(vertical_space().height(Length::Fixed(8.0)));
    bottom_col = bottom_col.push(
        text("Adapters")
            .size(ts.title_s.size)
            .color(s.on_surface_variant),
    );
    bottom_col = bottom_col.push(small_metadata_text(
        app,
        "press an adapter's name for its live traffic graph",
    ));
    let mut adapters_col = column![].spacing(8);
    if app.adapters.is_empty() {
        adapters_col = adapters_col.push(empty_state(app, empty_states::no_adapters_status()));
    }
    for r in &app.adapters {
        adapters_col = adapters_col.push(status_adapter_row(app, r));
    }
    bottom_col = bottom_col.push(adapters_col);

    let bottom_card = container(bottom_col)
        .padding(12)
        .style(t3::card(s, s.surface_container_lowest))
        .width(Length::Fill);

    let _ = RATE_HISTORY_LEN; // (documented window; the App enforces it)

    // --- the connection frame: left column + graph side by side -------
    // (stacked under the controls on narrow windows — see narrow_frame)
    let frame_content: Element<'_> = if narrow_frame {
        column![left_col, graph_panel]
            .spacing(12)
            .width(Length::Fill)
            .into()
    } else {
        row![left_col, graph_panel]
            .spacing(12)
            .width(Length::Fill)
            .into()
    };
    let frame = container(frame_content)
        .style(t3::card(s, state_bg))
        .padding(20)
        .width(Length::Fill);

    // --- ONE page scrollable below the frame (S13) ---------------------
    let mut below = column![].spacing(12).width(Length::Fill);
    if let Some(view) = recovery.filter(|view| view.phase != RecoveryPhase::Idle) {
        let headline = match view.phase {
            RecoveryPhase::Waiting => format!(
                "Waiting to retry · next attempt in {} s",
                view.retry_in_seconds.unwrap_or(0)
            ),
            RecoveryPhase::Retrying => "Reconnecting".into(),
            RecoveryPhase::Exhausted => "Automatic reconnection limit reached".into(),
            RecoveryPhase::InvalidConfiguration => {
                "Automatic reconnection stopped: invalid configuration".into()
            }
            RecoveryPhase::Idle => String::new(),
        };
        let attempt = match view.limit {
            Some(limit) => format!("Attempts started: {} of {limit}", view.attempts),
            None => format!("Attempts started: {} (unlimited)", view.attempts),
        };
        let mut card = column![section_heading(app, headline), text(attempt)].spacing(8);
        if let Some(reason) = &view.last_failure {
            card = card.push(text(reason));
        }
        if matches!(view.phase, RecoveryPhase::Waiting | RecoveryPhase::Retrying) {
            card = card.push(
                row![
                    m3_button(
                        "Retry now",
                        view.phase == RecoveryPhase::Waiting,
                        ButtonKind::Tonal,
                        Message::RetryNow(view.generation),
                        app
                    ),
                    m3_button(
                        "Cancel automatic reconnection",
                        true,
                        ButtonKind::Outlined,
                        Message::CancelRecovery(view.generation),
                        app
                    ),
                ]
                .spacing(8),
            );
        }
        below = below.push(
            container(card)
                .padding(12)
                .style(t3::card(s, s.surface_container_low)),
        );
    }
    // S19 (review fix): a KILL SWITCH banner when the tunnel FAILED with
    // the switch armed — the state give_up() leaves the machine in.
    if recovery.is_some_and(|view| view.system_proxy_blocked) {
        below = below.push(
            container(
                column![
                    text("KILL SWITCH ACTIVE - system-proxy traffic is blocked")
                        .size(ts.title_s.size)
                        .color(s.on_error_container),
                    text(
                        "the tunnel died on its own, so system traffic is being blocked \n                         (fail-closed) instead of leaking outside the tunnel. Connect again \n                         to resume, or turn the kill switch off in Settings → Network.",
                    )
                    .size(ts.body_s.size)
                    .color(s.on_error_container),
                ]
                .spacing(4),
            )
            .padding(14)
            .style(t3::card(s, s.error_container))
            .width(Length::Fill),
        );
    }
    below = below.push(diag_card);
    if comp_status.state == CompressionState::Off {
        below = below.push(row![
            secondary_text(app, format!("Compression: {comp_state_line}")).width(Length::Fill),
            m3_button(
                if app.compression_details {
                    "Hide details"
                } else {
                    "Details"
                },
                true,
                ButtonKind::Text,
                Message::CompressionDetails,
                app
            )
        ]);
    }
    if comp_status.state != CompressionState::Off || app.compression_details {
        below = below.push(compression_card);
    }
    below = below.push(bottom_card);
    let page_scroll = scrollable(container(below).width(Length::Fill))
        .width(Length::Fill)
        .height(Length::Fill);

    let head = column![frame, page_scroll]
        .spacing(12)
        .width(Length::Fill)
        .height(Length::Fill);
    scaffold_fixed(app, "Status", head.into())
}

/// Height of the Status screen's global graph panel (D22: a stable,
/// fixed container — S13 moved it INSIDE the connection frame; its
/// height stays fixed so nothing can re-flow the canvas).
pub const STATUS_GRAPH_HEIGHT: f32 = 240.0;

/// Width of the Status connection frame's left column (state text,
/// connect toggle, server picker) — the global graph fills the rest.
pub const STATUS_FRAME_LEFT_WIDTH: f32 = 296.0;

/// One adapter row for the Status screen's bottom card (D22): the NAME is
/// the expander (the user's ask), with live rate chips; expanding reveals
/// that adapter's mini graph, fed by the same 1 s per-adapter sampler the
/// Adapters tab uses.
fn status_adapter_row<'a>(app: &'a App, r: &'a crate::app::AdapterRow) -> Element<'a> {
    let s = app.theme.scheme;
    let ts = app.theme.ts;
    let v = &r.view;

    // The pressable name: arrow + name in one text button (no icon font
    // in the zero-dep build — plain glyphs, same as the Adapters tab).
    let arrow = if r.expanded { "-" } else { "+" };
    let mut line = row![button(
        row![
            text(arrow.to_string())
                .size(ts.body_m.size)
                .color(s.primary),
            text(util::short(&v.name, 32))
                .size(ts.body_m.size)
                .color(s.primary),
        ]
        .spacing(6)
        .align_y(iced::Alignment::Center),
    )
    .padding(Padding::new(4.0).left(8.0).right(8.0))
    .style(t3::text_button(s))
    .on_press(Message::AdapterExpanded(v.id.clone())),]
    .spacing(8)
    .align_y(iced::Alignment::Center);

    line = line.push(if !v.status_known {
        chip(
            "unknown",
            app,
            s.surface_container_high,
            s.on_surface_variant,
        )
    } else if v.up {
        chip("up", app, s.secondary_container, s.on_secondary_container)
    } else {
        chip("down", app, s.error_container, s.on_error_container)
    });
    if let Some(p) = app.priority_position_of(&v.id) {
        line = line.push(chip(
            format!("#{p}"),
            app,
            s.primary_container,
            s.on_primary_container,
        ));
    }
    if !r.selected {
        line = line.push(chip(
            "not bonded",
            app,
            s.surface_container_high,
            s.on_surface_variant,
        ));
    }

    let mut card_col = column![line].spacing(8);
    let last = app
        .adapter_rates
        .get(&v.id)
        .and_then(|series| series.back());
    if let Some(&(u, d)) = last {
        card_col = card_col.push(
            row![
                chip(
                    format!("↑ {}", crate::graph::format_rate(u as f64)),
                    app,
                    s.surface_container_high,
                    traffic(s).up,
                ),
                chip(
                    format!("↓ {}", crate::graph::format_rate(d as f64)),
                    app,
                    s.surface_container_high,
                    traffic(s).down,
                ),
            ]
            .spacing(8)
            .align_y(iced::Alignment::Center),
        );
    }

    if r.expanded {
        let samples: Vec<crate::graph::Sample> = app
            .adapter_rates
            .get(&v.id)
            .map(|series| series.iter().copied().collect())
            .unwrap_or_default();
        let carries_traffic = samples.iter().any(|(u, d)| *u > 0 || *d > 0);
        let mini = RateGraph {
            samples,
            style: RateGraphStyle {
                down_stroke: t3::col(traffic(s).down),
                down_fill: translucent(t3::col(traffic(s).down), 0.25),
                up_stroke: t3::col(traffic(s).up),
                up_fill: translucent(t3::col(traffic(s).up), 0.25),
                grid: translucent(t3::col(s.on_surface_variant), 0.30),
                label: t3::col(s.on_surface_variant),
            },
            font_size: ts.label_s.size,
            legend: false, // the Status graph owns the legend
        }
        .mini(110.0);
        let hint = if !app.is_connected() {
            "connect to see this adapter's tunnel traffic"
        } else if !r.selected {
            "not bonded — tick it on the Adapters tab to route tunnel traffic through it"
        } else if !carries_traffic {
            "bonded but idle — no tunnel bytes in the last 2 minutes"
        } else {
            "tunnel traffic through this adapter (↓ down / ↑ up, same colors \
             as the combined graph)"
        };
        card_col = card_col.push(
            container(mini)
                .padding(Padding::new(4.0).left(28.0).right(4.0).bottom(4.0))
                .style(t3::card(s, s.surface_container)),
        );
        card_col = card_col.push(small_metadata_text(app, hint).width(Length::Fill));
    }
    container(card_col)
        .padding(10)
        .style(t3::card(s, s.surface_container_low))
        .width(Length::Fill)
        .into()
}

// ---------------------------------------------------------------------------
// Servers
// ---------------------------------------------------------------------------

/// Servers screen: add-by-paste with parse preview + profile cards.
pub fn servers(app: &App) -> Element<'_> {
    let s = app.theme.scheme;
    let ts = app.theme.ts;

    // --- add by paste card -------------------------------------------------
    let paste_field = text_input(
        "paste a vless:// / vmess:// / ss:// / trojan:// link",
        &app.paste,
    )
    .on_input(Message::PasteChanged)
    .on_submit(Message::PasteAdd)
    .padding(10)
    .style(t3::text_field(s))
    .width(Length::Fill);

    let mut add_col = column![paste_field].spacing(10);
    match app.paste_preview.clone() {
        Some(Ok(p)) => {
            add_col = add_col.push(
                container(
                    column![
                        text(format!("{}  ·  {}", p.protocol, p.tag))
                            .size(ts.title_s.size)
                            .color(s.on_primary_container),
                        text(p.endpoint.clone())
                            .size(ts.body_m.size)
                            .color(s.on_primary_container)
                            .width(Length::Fill),
                        text(p.security.clone())
                            .size(ts.body_s.size)
                            .color(s.on_primary_container)
                            .width(Length::Fill),
                    ]
                    .spacing(4),
                )
                .padding(12)
                .style(t3::card(s, s.primary_container))
                .width(Length::Fill),
            );
        }
        Some(Err(e)) => {
            add_col = add_col.push(
                container(
                    text(format!("parse error: {e}"))
                        .size(ts.body_m.size)
                        .color(s.on_error_container)
                        .width(Length::Fill),
                )
                .padding(12)
                .style(t3::card(s, s.error_container))
                .width(Length::Fill),
            );
        }
        None => {
            add_col = add_col.push(secondary_text(
                app,
                "the parsed server appears here before it is added",
            ));
        }
    }
    add_col = add_col.push(
        row![
            m3_button(
                "Add server",
                !app.paste.trim().is_empty(),
                ButtonKind::Filled,
                Message::PasteAdd,
                app
            ),
            m3_button("Clear", true, ButtonKind::Text, Message::PasteClear, app),
        ]
        .spacing(8),
    );

    let mut col = column![container(add_col)
        .padding(16)
        .style(t3::card(s, s.surface_container_low))
        .width(Length::Fill)]
    .spacing(12);

    // --- notice -----------------------------------------------------------
    if let Some(n) = &app.notice {
        col = col.push(secondary_text(app, n.clone()).width(Length::Fill));
    }

    // --- profile cards ----------------------------------------------------
    let mut list = column![].spacing(8);
    if app.profiles.is_empty() {
        list = list.push(empty_state(app, empty_states::no_servers()));
    }
    for p in &app.profiles {
        list = list.push(profile_card(app, p));
    }
    col = col.push(
        container(list)
            .padding(16)
            .style(t3::card(s, s.surface_container_lowest))
            .width(Length::Fill),
    );

    // --- export stub (Service trait gap, wave 3) --------------------------
    col = col.push(
        row![
            m3_button(
                "Export link",
                false,
                ButtonKind::Outlined,
                Message::PasteClear,
                app
            ),
            metadata_text(app, "Sharing server credentials is unavailable.").width(Length::Fill),
        ]
        .spacing(10)
        .align_y(iced::Alignment::Center),
    );

    scaffold(app, "Servers", col.into())
}

fn profile_card<'a>(app: &'a App, p: &'a ProfileView) -> Element<'a> {
    let s = app.theme.scheme;

    let latency_chip = match app.latency.get(&p.id) {
        Some(LatencyState::InFlight) => chip(
            "testing…",
            app,
            s.surface_container_high,
            s.on_surface_variant,
        ),
        Some(LatencyState::Done(Ok(ms))) => chip(
            util::fmt_ms(*ms),
            app,
            s.tertiary_container,
            s.on_tertiary_container,
        ),
        Some(LatencyState::Done(Err(_))) => {
            chip("test failed", app, s.error_container, s.on_error_container)
        }
        None => chip(
            "untested",
            app,
            s.surface_container_high,
            s.on_surface_variant,
        ),
    };

    let active_badge = if p.active {
        chip("active", app, s.primary_container, s.on_primary_container)
    } else {
        chip(
            p.protocol.clone(),
            app,
            s.surface_container_high,
            s.on_surface_variant,
        )
    };

    let row1 = row![
        card_heading(app, util::short(&p.tag, 36)).width(Length::Fill),
        active_badge,
        latency_chip,
    ]
    .spacing(8)
    .align_y(iced::Alignment::Center);

    // Keep server details on their own full-width line so long endpoints
    // wrap without squeezing the action buttons off the card.
    let endpoint =
        secondary_text(app, format!("{}  ·  {}", p.protocol, p.endpoint)).width(Length::Fill);

    let actions = row![
        m3_button(
            "Use",
            !p.active,
            ButtonKind::Tonal,
            Message::SetActive(p.id.clone()),
            app
        ),
        m3_button(
            "Edit",
            true,
            ButtonKind::Text,
            Message::EditServer(p.id.clone()),
            app
        ),
        m3_button(
            "Test latency",
            true,
            ButtonKind::Text,
            Message::LatencyTest(p.id.clone()),
            app
        ),
        m3_button(
            "Delete",
            true,
            ButtonKind::ErrorText,
            Message::RemoveProfile(p.id.clone()),
            app
        ),
    ]
    .spacing(8)
    .align_y(iced::Alignment::Center);

    let mut details = column![row1].spacing(6);
    if !p.remark.is_empty() {
        details = details.push(secondary_text(app, p.remark.clone()).width(Length::Fill));
    }
    details = details.push(endpoint);
    if let Some(LatencyState::Done(Err(error))) = app.latency.get(&p.id) {
        details = details
            .push(error_text(app, format!("Latency test failed: {error}")).width(Length::Fill));
    }
    container(details.push(actions))
        .padding(14)
        .style(t3::card(s, s.surface_container_low))
        .width(Length::Fill)
        .into()
}

// ---------------------------------------------------------------------------
// S19: server Edit dialog (full-window modal)
// ---------------------------------------------------------------------------

/// One `[label | text field]` row of the edit form.
fn edit_field_row<'a>(
    app: &'a App,
    label: &'a str,
    value: &'a str,
    field: EditField,
    placeholder: &'a str,
    secret: bool,
) -> iced::widget::Row<'a, Message> {
    let s = app.theme.scheme;
    let ts = app.theme.ts;
    let mut input = text_input(placeholder, value)
        .on_input(move |t| Message::EditField(field, t))
        .padding(6)
        .width(Length::Fixed(260.0))
        .style(t3::text_field(s));
    if secret {
        input = input.on_submit(Message::EditSave).size(ts.body_s.size); // credentials read a touch smaller
    } else {
        input = input.on_submit(Message::EditSave);
    }
    row![
        text(label)
            .size(app.theme.ts.body_m.size)
            .color(s.on_surface_variant)
            .width(Length::Fixed(150.0)),
        input,
    ]
    .spacing(10)
    .align_y(iced::Alignment::Center)
}

/// S19: the server Edit dialog — a full-window modal layer (the S16
/// title-menu overlay discipline): a dim backdrop that cancels on click,
/// with a centered card carrying the editable fields. REALITY-only fields
/// render only for REALITY profiles (the service ignores them otherwise).
pub fn edit_overlay(app: &App) -> Element<'_> {
    let s = app.theme.scheme;
    let ts = app.theme.ts;
    let Some(d) = &app.edit else {
        // Not open (the caller gates on edit.is_some(); render nothing
        // clickable either way).
        return container(vertical_space().height(Length::Shrink))
            .width(Length::Fill)
            .height(Length::Fill)
            .into();
    };

    let mut form = column![
        section_heading(
            app,
            format!("Edit server — {} · {}", d.protocol, d.security)
        )
        .width(Length::Fill),
        edit_field_row(app, "name", &d.tag, EditField::Tag, "server name", false),
        edit_field_row(
            app,
            "remark",
            &d.remark,
            EditField::Remark,
            "free-form note",
            false
        ),
        edit_field_row(
            app,
            "address",
            &d.address,
            EditField::Address,
            "host or IP",
            false
        ),
        edit_field_row(app, "port", &d.port, EditField::Port, "1-65535", false),
        edit_field_row(
            app,
            "identity (UUID)",
            &d.identity,
            EditField::Identity,
            "vless UUID",
            true
        ),
    ]
    .spacing(10);

    if d.is_reality() {
        form = form.push(metadata_text(app, "REALITY security (vless+reality+tcp)"));
        form = form.push(edit_field_row(
            app,
            "SNI",
            &d.sni,
            EditField::Sni,
            "server name indication",
            false,
        ));
        form = form.push(edit_field_row(
            app,
            "fingerprint",
            &d.fingerprint,
            EditField::Fingerprint,
            "uTLS fingerprint (chrome…)",
            false,
        ));
        form = form.push(edit_field_row(
            app,
            "public key",
            &d.public_key,
            EditField::PublicKey,
            "pbk",
            true,
        ));
        form = form.push(edit_field_row(
            app,
            "short ID",
            &d.short_id,
            EditField::ShortId,
            "sid",
            false,
        ));
        form = form.push(edit_field_row(
            app,
            "spiderX",
            &d.spider_x,
            EditField::SpiderX,
            "empty = /",
            false,
        ));
    } else {
        form = form.push(metadata_text(
            app,
            "security fields apply to REALITY profiles only",
        ));
    }

    if let Some(err) = &d.error {
        form = form.push(
            container(
                text(format!("save failed: {err}"))
                    .size(ts.body_s.size)
                    .color(s.on_error_container)
                    .width(Length::Fill),
            )
            .padding(10)
            .style(t3::card(s, s.error_container))
            .width(Length::Fill),
        );
    }

    form = form.push(
        row![
            m3_button(
                if d.saving { "saving…" } else { "Save" },
                !d.saving,
                ButtonKind::Filled,
                Message::EditSave,
                app
            ),
            m3_button("Cancel", true, ButtonKind::Text, Message::EditCancel, app),
        ]
        .spacing(8)
        .align_y(iced::Alignment::Center),
    );
    form = form.push(
        metadata_text(
            app,
            "editing the ACTIVE server applies on the next reconnect",
        )
        .width(Length::Fill),
    );

    // Scrollable so the form never overflows short windows.
    let card = container(
        scrollable(column![form].spacing(4).width(Length::Fill))
            .height(Length::Fill)
            .width(Length::Fill),
    )
    .padding(20)
    .style(t3::card(s, s.surface_container_low))
    .width(Length::Fixed(520.0))
    .height(Length::Fill)
    .max_height(560.0);

    // Dim backdrop: click cancels; the card centers.
    let backdrop = mouse_area(
        container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(iced::alignment::Horizontal::Center)
            .align_y(iced::alignment::Vertical::Center)
            .padding(24)
            .style(move |_t| iced::widget::container::Style {
                background: Some(iced::Background::Color(iced::Color::from_rgba(
                    0.0, 0.0, 0.0, 0.45,
                ))),
                ..Default::default()
            }),
    )
    .on_press(Message::EditCancel)
    .interaction(iced::mouse::Interaction::Pointer);

    backdrop.into()
}

// ---------------------------------------------------------------------------
// Routing
// ---------------------------------------------------------------------------

/// Routing screen: ordered rule table editor.
pub fn routing(app: &App) -> Element<'_> {
    let s = app.theme.scheme;
    let ts = app.theme.ts;

    let dirty = app.rules != app.rules_saved;
    let toolbar = row![
        m3_button(
            "Add rule",
            true,
            ButtonKind::Filled,
            Message::RuleAdded,
            app
        ),
        m3_button("Apply", dirty, ButtonKind::Tonal, Message::RulesApply, app),
        m3_button(
            "Revert",
            dirty,
            ButtonKind::Text,
            Message::RulesReverted,
            app
        ),
        horizontal_space().width(Length::Fill),
        match &app.rules_status {
            Some(t) => secondary_text(app, t.clone()),
            None => secondary_text(app, "first match wins, top to bottom"),
        },
    ]
    .spacing(8)
    .align_y(iced::Alignment::Center);

    let mut rows = column![toolbar].spacing(8);

    // --- S10: exclusions import (v2rayN parity) -----------------------------
    let import_row = row![
        text("import exclusions")
            .size(ts.body_m.size)
            .color(s.on_surface_variant)
            .width(Length::Fixed(150.0)),
        text_input(
            "file path — .txt domain list or v2rayN routing .json",
            &app.rules_import_path,
        )
        .on_input(Message::RulesImportPathChanged)
        .padding(8)
        .style(t3::text_field(s))
        .width(Length::Fill),
        m3_button(
            "Import",
            !app.rules_import_path.trim().is_empty(),
            ButtonKind::Tonal,
            Message::RulesImport,
            app
        ),
    ]
    .spacing(8)
    .align_y(iced::Alignment::Center);
    let import_hint = text(
        "one domain / IP / CIDR per line (# comments) — or a v2rayN routing-rules \
         JSON; entries join the DRAFT as direct rules, skipped lines land in the \
         log; press Apply to activate",
    )
    .size(ts.body_s.size)
    .color(s.on_surface_variant);
    let import_card = container(column![import_row, import_hint].spacing(6))
        .padding(12)
        .style(t3::card(s, s.surface_container))
        .width(Length::Fill);

    rows = rows.push(import_card);

    if app.rules.is_empty() {
        rows = rows.push(empty_state(app, empty_states::no_rules()));
    }
    for (i, r) in app.rules.iter().enumerate() {
        rows = rows.push(rule_row(app, i, r));
    }

    let card = container(rows)
        .padding(16)
        .style(t3::card(s, s.surface_container_low))
        .width(Length::Fill);

    scaffold(app, "Routing", column![card].width(Length::Fill).into())
}

fn rule_row<'a>(app: &'a App, i: usize, r: &'a RuleRow) -> Element<'a> {
    let s = app.theme.scheme;
    let labels = ["Domain suffix", "Domain keyword", "IP range (CIDR)", "Any"];
    let current = RULE_KINDS
        .iter()
        .position(|k| *k == r.kind)
        .map(|i| labels[i]);
    let kind = pick_list(labels, current, move |label| {
        let k = RULE_KINDS[labels.iter().position(|l| *l == label).expect("known rule")];
        Message::RuleKind(i, k.to_string())
    })
    .width(Length::Fixed(170.0))
    .padding(6)
    .style(t3::pick_list_style(s))
    .menu_style(t3::menu_style(s));

    let value = text_input("match value", &r.value)
        .on_input(move |v| Message::RuleValue(i, v))
        .padding(8)
        .style(t3::text_field(s))
        .width(Length::Fill);

    let action = pick_list(RULE_ACTIONS, Some(r.action.as_str()), move |a| {
        Message::RuleAction(i, a.to_string())
    })
    .width(Length::Fixed(130.0))
    .padding(6)
    .style(t3::pick_list_style(s))
    .menu_style(t3::menu_style(s));

    container(
        column![
            row![
                text(format!("{}. ", i + 1))
                    .size(app.theme.ts.label_l.size)
                    .color(s.on_surface_variant),
                kind,
                horizontal_space(),
                action,
                m3_button(
                    "Remove",
                    true,
                    ButtonKind::ErrorText,
                    Message::RuleRemoved(i),
                    app
                ),
            ]
            .spacing(8)
            .align_y(iced::Alignment::Center),
            value
        ]
        .spacing(6),
    )
    .into()
}

// ---------------------------------------------------------------------------
// Adapters (S7: bonded-adapter selection)
// ---------------------------------------------------------------------------

/// The Adapters screen: one checkbox row per network adapter (name,
/// description, IPv4 chips, up/down chip) + Apply / Revert / Refresh.
///
/// Semantics (mirrors the Routing editor): rows are a DRAFT; Apply pushes
/// the selected ids through `set_bonded_adapters` (the service persists and
/// restarts a live session); Revert drops the draft; Refresh re-enumerates
/// (USB NICs come and go). An adapter without IPv4 can be checked but is
/// skipped by the service at connect time (shown by its "no IPv4" chip).
pub fn adapters(app: &App) -> Element<'_> {
    let s = app.theme.scheme;
    let ts = app.theme.ts;

    let dirty = app.adapters_dirty();
    let selected = app.adapters.iter().filter(|r| r.selected).count();
    let priority_mode = app.settings.merge_policy == "priority";

    // --- UI-A/B/C: search / sort / group controls -------------------------
    let search = text_input("search adapter…", &app.adapter_search)
        .on_input(Message::AdapterSearchChanged)
        .padding(6)
        .width(Length::Fixed(200.0))
        .style(t3::text_field(s));

    let sort_pick = pick_list(
        [
            mt_service::AdapterSortCriteria::Name.label(),
            mt_service::AdapterSortCriteria::Ip.label(),
            mt_service::AdapterSortCriteria::Status.label(),
        ],
        Some(app.adapter_sort_criteria.label()),
        |l| {
            let c = match l {
                "Name" => mt_service::AdapterSortCriteria::Name,
                "IP" => mt_service::AdapterSortCriteria::Ip,
                "Status" => mt_service::AdapterSortCriteria::Status,
                _ => mt_service::AdapterSortCriteria::Name,
            };
            Message::AdapterSortChanged(c)
        },
    )
    .width(Length::Fixed(130.0))
    .padding(6)
    .style(t3::pick_list_style(s))
    .menu_style(t3::menu_style(s));

    let dir_pick = pick_list(
        [
            mt_service::SortDirection::Ascending.label(),
            mt_service::SortDirection::Descending.label(),
        ],
        Some(app.adapter_sort_direction.label()),
        |l| {
            let d = match l {
                "Ascending" => mt_service::SortDirection::Ascending,
                "Descending" => mt_service::SortDirection::Descending,
                _ => mt_service::SortDirection::Ascending,
            };
            Message::AdapterSortDirectionChanged(d)
        },
    )
    .width(Length::Fixed(130.0))
    .padding(6)
    .style(t3::pick_list_style(s))
    .menu_style(t3::menu_style(s));

    let group_pick = pick_list(
        [
            mt_service::AdapterGroupMode::AllTogether.label(),
            mt_service::AdapterGroupMode::AdapterType.label(),
            mt_service::AdapterGroupMode::WiredWireless.label(),
        ],
        Some(app.adapter_group_mode.label()),
        |l| {
            let m = match l {
                "All Adapters" => mt_service::AdapterGroupMode::AllTogether,
                "Type" => mt_service::AdapterGroupMode::AdapterType,
                "Wired / Wireless" => mt_service::AdapterGroupMode::WiredWireless,
                _ => mt_service::AdapterGroupMode::AllTogether,
            };
            Message::AdapterGroupChanged(m)
        },
    )
    .width(Length::Fixed(150.0))
    .padding(6)
    .style(t3::pick_list_style(s))
    .menu_style(t3::menu_style(s));

    // Two rows: search/sort fit the supported minimum width without a
    // horizontal scrollbar; group + apply actions get their own line.
    let search_sort = row![
        text("search")
            .size(ts.body_m.size)
            .color(s.on_surface_variant),
        search,
        text("sort by")
            .size(ts.body_m.size)
            .color(s.on_surface_variant),
        sort_pick,
        text("dir").size(ts.body_m.size).color(s.on_surface_variant),
        dir_pick,
    ]
    .spacing(8)
    .align_y(iced::Alignment::Center);
    let group_actions = row![
        text("group by")
            .size(ts.body_m.size)
            .color(s.on_surface_variant),
        group_pick,
        horizontal_space().width(Length::Fill),
        m3_button(
            "Apply",
            dirty,
            ButtonKind::Filled,
            Message::AdaptersApply,
            app
        ),
        m3_button(
            "Revert",
            dirty,
            ButtonKind::Text,
            Message::AdaptersReverted,
            app
        ),
        m3_button(
            "Refresh",
            true,
            ButtonKind::Tonal,
            Message::AdaptersRefresh,
            app
        ),
    ]
    .spacing(8)
    .align_y(iced::Alignment::Center);
    let controls = column![
        search_sort,
        group_actions,
        checkbox("Selected first", app.settings.selected_first)
            .on_toggle(Message::SelectedFirst)
            .style(t3::checkbox(s))
    ]
    .spacing(8);

    let adapter_status = app.adapters_status.clone().unwrap_or_else(|| {
        format!(
            "{selected} selected · Numbers show bonding priority{}",
            if priority_mode {
                " (priority policy: fills #1 until saturated, then #2…)"
            } else {
                " (used by the 'priority' policy)"
            }
        )
    });

    let mut explainer = column![row![
        secondary_text(
            app,
            "Select adapters, then Apply. With none selected, Windows chooses the route."
        )
        .width(Length::Fill),
        m3_button(
            if app.adapter_help {
                "Hide help"
            } else {
                "How bonding works"
            },
            true,
            ButtonKind::Text,
            Message::AdapterHelp,
            app
        )
    ]]
    .spacing(6);
    if app.adapter_help {
        explainer = explainer.push(
            text(
                "Check the network adapters the tunnel should bond across — each \
             checked adapter gets its own engine bound to that NIC \
             (sendThrough). The ORDER of the checked rows is the ADAPTER \
             PRIORITY: with the \"priority\" merge policy (Settings) traffic \
             fills adapter #1 until its bandwidth is saturated, then the \
             overflow goes to #2, then #3 — reorder with Up and Down. Other policies \
             ignore the order. Bonding mode \"stream\" (Settings → Advanced) \
             additionally needs mt-merge-server on the tunnel server plus an \
             Xray finalRules allow for the merge port (re-run \
             server/setup-xray-reality.sh on the VM). Expand a row (+, or \
             press the adapter's name on the Status tab) for that adapter's \
             live traffic graph. No selection = a single link and Windows \
             picks the route.",
            )
            .size(ts.body_s.size)
            .color(s.on_surface_variant)
            .width(Length::Fill),
        );
    }

    let groups = app.adapter_groups();
    let total_rows: usize = groups.iter().map(|(_, rows)| rows.len()).sum();

    let rows = {
        let mut rows = column![
            controls,
            secondary_text(app, adapter_status).width(Length::Fill),
            explainer,
        ]
        .spacing(10);
        if total_rows == 0 {
            rows = rows.push(empty_state(app, empty_states::no_adapters()));
        }
        for (group_label, group_rows) in &groups {
            // Group header.
            rows = rows.push(
                container(
                    text(group_label.clone())
                        .size(ts.label_l.size)
                        .color(s.primary)
                        .width(Length::Fill),
                )
                .padding(
                    Padding::new(8.0)
                        .left(14.0)
                        .right(14.0)
                        .top(10.0)
                        .bottom(4.0),
                )
                .style(move |_t| iced::widget::container::Style {
                    background: t3::bg(s.surface_container_lowest),
                    ..Default::default()
                })
                .width(Length::Fill),
            );
            let selected_total = app.adapters.iter().filter(|r| r.selected).count();
            for r in group_rows {
                let v = &r.view;
                let arrow = if r.expanded { "-" } else { "+" };
                let pos = app
                    .adapters
                    .iter()
                    .filter(|row| row.selected)
                    .position(|row| row.view.id == v.id)
                    .map(|p| p + 1);
                let row_id = v.id.clone();
                let mut line = row![
                    // D20: expand/collapse the per-interface graph.
                    button(text(arrow.to_string()).size(ts.body_m.size))
                        .padding(Padding::new(2.0).left(6.0).right(6.0))
                        .style(t3::text_button(s))
                        .on_press(Message::AdapterExpanded(row_id.clone())),
                    checkbox(v.name.clone(), r.selected)
                        .size(ts.body_m.size)
                        .spacing(8)
                        .on_toggle(move |_| Message::AdapterToggled(row_id.clone()))
                        .style(t3::checkbox(s))
                        .width(Length::Fill),
                ]
                .spacing(8)
                .align_y(iced::Alignment::Center);

                // S11: priority position chip on every bonded row.
                if let Some(p) = pos {
                    line = line.push(chip(
                        format!("#{p}"),
                        app,
                        s.primary_container,
                        s.on_primary_container,
                    ));
                }
                line = line.push(if !v.status_known {
                    chip(
                        "unknown",
                        app,
                        s.surface_container_high,
                        s.on_surface_variant,
                    )
                } else if v.up {
                    chip("up", app, s.secondary_container, s.on_secondary_container)
                } else {
                    chip("down", app, s.error_container, s.on_error_container)
                });
                // Variable-length details use a full-width area beneath the controls.
                let can_up = pos.is_some_and(|p| p > 1);
                let can_down = pos.is_some_and(|p| p < selected_total);
                let move_id = v.id.clone();
                line = line.push(
                    button(text("Up").size(ts.body_m.size))
                        .padding(Padding::new(2.0).left(6.0).right(6.0))
                        .style(t3::text_button(s))
                        .on_press_maybe(
                            can_up.then_some(Message::AdapterMoved(move_id.clone(), -1)),
                        ),
                );
                line = line.push(
                    button(text("Down").size(ts.body_m.size))
                        .padding(Padding::new(2.0).left(6.0).right(6.0))
                        .style(t3::text_button(s))
                        .on_press_maybe(can_down.then_some(Message::AdapterMoved(move_id, 1))),
                );

                let mut details = column![].spacing(4);
                if !v.description.is_empty() {
                    details = details.push(
                        secondary_text(app, util::short(&v.description, 40)).width(Length::Fill),
                    );
                }
                if v.ipv4.is_empty() {
                    details = details.push(chip(
                        "no IPv4",
                        app,
                        s.error_container,
                        s.on_error_container,
                    ));
                } else {
                    details = details.push(
                        metadata_text(app, format!("IPv4: {}", v.ipv4.join(" · ")))
                            .width(Length::Fill),
                    );
                }
                if !v.ipv6.is_empty() {
                    details = details.push(
                        metadata_text(app, format!("IPv6: {}", v.ipv6.join(" · ")))
                            .width(Length::Fill),
                    );
                }

                // Keep the expandable graph in the same adapter card.
                let mut card_col = column![line, details].spacing(8);
                if r.expanded {
                    let samples: Vec<crate::graph::Sample> = app
                        .adapter_rates
                        .get(&v.id)
                        .map(|series| series.iter().copied().collect())
                        .unwrap_or_default();
                    let carries_traffic = samples.iter().any(|(u, d)| *u > 0 || *d > 0);
                    let mini = RateGraph {
                        samples,
                        style: RateGraphStyle {
                            down_stroke: t3::col(traffic(s).down),
                            down_fill: translucent(t3::col(traffic(s).down), 0.25),
                            up_stroke: t3::col(traffic(s).up),
                            up_fill: translucent(t3::col(traffic(s).up), 0.25),
                            grid: translucent(t3::col(s.on_surface_variant), 0.30),
                            label: t3::col(s.on_surface_variant),
                        },
                        font_size: ts.label_s.size,
                        legend: false, // the Status graph owns the legend
                    }
                    .mini(110.0);
                    let hint = if !app.is_connected() {
                        "connect to see this adapter's tunnel traffic".to_string()
                    } else if !r.selected {
                        "not bonded — tick the adapter to route tunnel traffic through it"
                            .to_string()
                    } else {
                        let prio = match app.priority_position_of(&v.id) {
                            Some(p) => format!("priority #{p}"),
                            None => "bonded".to_string(),
                        };
                        if !carries_traffic {
                            format!("{prio} — no tunnel bytes in the last 2 minutes")
                        } else {
                            format!(
                                "{prio} — tunnel traffic through this adapter \
                                 (↓ down / ↑ up, same colors as the Status graph)"
                            )
                        }
                    };
                    card_col = card_col.push(
                        container(mini)
                            .padding(Padding::new(4.0).left(28.0).right(4.0).bottom(4.0))
                            .style(t3::card(s, s.surface_container)),
                    );
                    card_col = card_col.push(small_metadata_text(app, hint));
                }
                rows = rows.push(
                    container(card_col)
                        .padding(14)
                        .style(t3::card(s, s.surface_container_low))
                        .width(Length::Fill),
                );
            }
        }
        rows
    };

    let card = container(rows)
        .padding(16)
        .style(t3::card(s, s.surface_container_low))
        .width(Length::Fill);

    scaffold(app, "Adapters", column![card].width(Length::Fill).into())
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

/// S18: the accent wheel's selection marker — a canvas overlay stacked on
/// the wheel image, drawing a filled disc of the CURRENT seed color with
/// an on-surface ring (visible over any wheel hue). The canvas is sized
/// to the same square as the wheel, so [`theme::wheel_marker_position`]'s
/// local coordinates line up with the image underneath.
#[derive(Debug, Clone, Copy)]
pub struct WheelMarker {
    /// The seed whose wheel position the marker shows.
    pub seed: u32,
    /// Ring color (on_surface — theme-dependent).
    pub ring: iced::Color,
}

impl canvas::Program<Message> for WheelMarker {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &iced::Renderer,
        _theme: &iced::Theme,
        bounds: iced::Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let side = bounds.width.min(bounds.height).max(1.0);
        let p = crate::theme::wheel_marker_position(self.seed, side);
        let c = mt_m3::M3Color::from_argb(self.seed);
        // Halo + disc + ring: readable over identical hues and at the rim.
        frame.fill(
            &canvas::Path::circle(p, 9.0),
            iced::Color::from(c).scale_alpha(0.35),
        );
        frame.fill(&canvas::Path::circle(p, 6.0), iced::Color::from(c));
        frame.stroke(
            &canvas::Path::circle(p, 6.0),
            canvas::Stroke::default()
                .with_color(self.ring)
                .with_width(2.0),
        );
        vec![frame.into_geometry()]
    }
}

/// Settings screen: accent color wheel + presets + seed, theme mode
/// (system/light/dark), system proxy, merge policy, autostart — all
/// mapped onto SettingsView with immediate save.
pub fn settings(app: &App) -> Element<'_> {
    let s = app.theme.scheme;
    let ts = app.theme.ts;

    // Appearance card ------------------------------------------------------
    //
    // S18: the accent picker is a color WHEEL (click or drag; the seed
    // updates live and persists on release) — the 8 presets and the
    // numeric seed field stay for exact values. Next to it, the
    // appearance MODE picks system / light / dark.
    let wheel_img = image(image::Handle::from_rgba(
        t3::COLOR_WHEEL_PX,
        t3::COLOR_WHEEL_PX,
        t3::COLOR_WHEEL_BYTES.to_vec(),
    ))
    .width(Length::Fixed(t3::COLOR_WHEEL_DRAW))
    .height(Length::Fixed(t3::COLOR_WHEEL_DRAW));
    let marker = Canvas::new(WheelMarker {
        seed: app.settings.theme_seed,
        ring: t3::col(s.on_surface),
    })
    .width(Length::Fixed(t3::COLOR_WHEEL_DRAW))
    .height(Length::Fixed(t3::COLOR_WHEEL_DRAW));
    let wheel = mouse_area(stack![wheel_img, marker])
        .on_press(Message::WheelPressed)
        .on_release(Message::WheelReleased)
        .on_move(Message::WheelMoved)
        .interaction(iced::mouse::Interaction::Crosshair);

    // The current accent: a filled chip + hex readout (also the rig's
    // pixel-assertion target — the chip shows the picked seed verbatim).
    let seed = app.settings.theme_seed;
    let seed_chip = container(vertical_space().height(Length::Fixed(28.0)))
        .width(Length::Fixed(48.0))
        .style(move |_t| iced::widget::container::Style {
            background: t3::bg(mt_m3::M3Color::from_argb(seed)),
            border: t3::border(8.0, s.on_surface_variant, 1.0),
            ..Default::default()
        });
    let hex = format!("#{seed:06X}", seed = seed & 0xFF_FFFF);

    let mut swatches = row![].spacing(8);
    for seed in t3::SEED_SWATCHES {
        let selected = seed == app.settings.theme_seed;
        let sw = button(
            container(vertical_space().height(Length::Fixed(28.0)))
                .width(Length::Fixed(40.0))
                .style(move |_t| iced::widget::container::Style {
                    background: t3::bg(mt_m3::M3Color::from_argb(seed)),
                    border: if selected {
                        t3::border(14.0, s.on_surface, 2.0)
                    } else {
                        t3::border_plain(14.0)
                    },
                    ..Default::default()
                }),
        )
        .style(t3::text_button(s))
        .padding(0)
        .on_press(Message::SeedSwatch(seed));
        swatches = swatches.push(sw);
    }

    let seed_field = text_input("decimal or 0xRRGGBB", &app.seed_text)
        .on_input(Message::SeedFieldChanged)
        .on_submit(Message::SeedCommitted)
        .padding(8)
        .width(Length::Fixed(180.0))
        .style(t3::text_field(s));

    // S18 appearance mode: segmented System / Light / Dark (selected =
    // filled). System shows what it currently resolves to.
    let mode = app.settings.theme_mode();
    let mode_button = |label: &str, m: ThemeMode, msg: Message| {
        m3_button(
            label,
            true,
            if mode == m {
                ButtonKind::Filled
            } else {
                ButtonKind::Outlined
            },
            msg,
            app,
        )
    };
    let mode_caption = match mode {
        ThemeMode::System => format!(
            "system — currently {}",
            if app.theme_dark() { "dark" } else { "light" }
        ),
        ThemeMode::Light => "light — always".to_string(),
        ThemeMode::Dark => "dark — always".to_string(),
    };
    let mode_row = row![
        mode_button(
            "System",
            ThemeMode::System,
            Message::ThemeModePicked("system".into())
        ),
        mode_button(
            "Light",
            ThemeMode::Light,
            Message::ThemeModePicked("light".into())
        ),
        mode_button(
            "Dark",
            ThemeMode::Dark,
            Message::ThemeModePicked("dark".into())
        ),
    ]
    .spacing(8);

    let appearance = column![
        section_heading(app, "Appearance"),
        row![
            wheel,
            help_icon(
                "Click and drag on the color wheel to pick a custom accent color. \
                 The selected color is used for buttons, toggles, and other UI accents. \n\n\
                 Alternatively, click a preset swatch or enter a hex/decimal value in the seed field.",
                app
            ),
            column![
                metadata_text(app, "accent color"),
                row![
                    seed_chip,
                    primary_text(app, hex)
                ]
                .spacing(10)
                .align_y(iced::Alignment::Center),
                swatches,
                row![
                    seed_field,
                    m3_button(
                        "Set seed",
                        true,
                        ButtonKind::Tonal,
                        Message::SeedCommitted,
                        app
                    ),
                ]
                .spacing(8),
            ]
            .spacing(10),
        ]
        .spacing(20)
        .align_y(iced::Alignment::Start),
        metadata_text(app, "mode"),
        mode_row,
        metadata_text(app, mode_caption),
    ]
    .spacing(10);

    let recovery = &app.settings.auto_reconnect;
    let repair_limits = recovery.validate().is_err();
    let attempts_value = app
        .recovery_attempts_draft
        .clone()
        .unwrap_or_else(|| recovery.max_attempts.to_string());
    let interval_value = app
        .recovery_interval_draft
        .clone()
        .unwrap_or_else(|| recovery.interval_seconds.to_string());
    let mut unlimited = toggler(recovery.unlimited)
        .label("Unlimited retries")
        .style(t3::switch(s));
    let mut attempts = text_input("1–999", &attempts_value).width(100);
    let mut interval = text_input("1–3600", &interval_value).width(100);
    if recovery.enabled {
        unlimited = unlimited.on_toggle(Message::AutoReconnectUnlimited);
    }
    if recovery.enabled || repair_limits {
        interval = interval.on_input(Message::AutoReconnectIntervalEdited);
    }
    if (recovery.enabled && !recovery.unlimited) || repair_limits {
        attempts = attempts.on_input(Message::AutoReconnectAttemptsEdited);
    }
    let automatic_reconnection = column![
        section_heading(app, "Connection · Automatic Reconnection"),
        toggler(recovery.enabled)
            .label("Reconnect after an unexpected loss")
            .on_toggle(Message::AutoReconnectToggled)
            .style(t3::switch(s)),
        unlimited,
        row![text("Maximum attempts"), attempts].spacing(8),
        row![text("Retry interval (seconds)"), interval].spacing(8),
        row![
            m3_button(
                "Save retry limits",
                (recovery.enabled || repair_limits)
                    && (app.recovery_attempts_draft.is_some() || app.recovery_interval_draft.is_some()),
                ButtonKind::Tonal,
                Message::AutoReconnectSaveLimits,
                app
            ),
            help_icon("An attempt counts when it starts. The interval runs after a failure ends. Link and carrier repairs do not use attempts. Unlimited retries can still be cancelled.", app),
        ].spacing(8),
    ].spacing(10);

    // Network card ---------------------------------------------------------
    let network = column![
        section_heading(app, "Network"),
        row![
            toggler(app.settings.system_proxy)
                .label("set system proxy while connected")
                .size(28.0)
                .on_toggle(Message::SystemProxyToggled)
                .style(t3::switch(s)),
            // Help icon for system proxy
            help_icon(
                "When enabled, MultiTunnel configures the Windows system proxy (WinINET) to route \
                 HTTP/HTTPS traffic through the tunnel. Requires elevation on first use.",
                app
            ),
        ]
        .spacing(6)
        .align_y(iced::Alignment::Center),
        row![
            toggler(app.settings.kill_switch)
                .label("kill switch (block traffic if the tunnel dies)")
                .size(28.0)
                .on_toggle(Message::KillSwitchToggled)
                .style(t3::switch(s)),
            // Help icon for kill switch
            help_icon(
                "When ON and the tunnel dies spontaneously, the system proxy points to a dead port \
                 (fail-closed) so apps fail instead of leaking traffic. Manual disconnect always restores \
                 the proxy. Does not affect SOCKS/HTTP port traffic (already fail-closed).",
                app
            ),
        ]
        .spacing(6)
        .align_y(iced::Alignment::Center),
        text(
            "on: when the tunnel dies on its own, the system proxy is pointed at a \
             dead local port — apps FAIL instead of silently leaking outside the \
             tunnel (fail-closed). Connect again to resume, or toggle this off to \
             restore direct traffic. A MANUAL disconnect always restores. Guards \
             system-proxy traffic; apps using the SOCKS/HTTP port already fail \
             closed while the tunnel is down. off (default): the proxy is \
             restored on a spontaneous death and traffic goes direct (fail-open).",
        )
        .size(ts.body_s.size)
        .color(s.on_surface_variant),
        // S21 (feature o): the fair-share bandwidth scheduler.
        row![
            toggler(app.settings.qos_fair)
                .label("QoS fair share (stop one app hogging all bandwidth)")
                .size(28.0)
                .on_toggle(Message::QosToggled)
                .style(t3::switch(s)),
            // Help icon for QoS - inline help on hover (iced 0.13: no keyboard focus)
            help_icon(
                "When enabled, connections to the same destination share bandwidth equally. \
                 Prevents a single download from starving other traffic. \
                 Grouping is by destination domain/IP.",
                app
            ),
        ]
        .spacing(6)
        .align_y(iced::Alignment::Center),
        text(
            "on: connections are grouped by the site they talk to; when two or \
             more groups race for a loaded tunnel, each gets an equal share — \
             a single download cannot starve everything else. One group alone \
             (or an idle tunnel) runs at full speed. Applies immediately, no \
             reconnect. off (default): every connection competes freely and \
             one busy site can take all of it. Note: grouping is per \
             destination — a download manager spreading over many servers \
             counts as several groups.",
        )
        .size(ts.body_s.size)
        .color(s.on_surface_variant),
        row![
            text("merge policy")
                .size(ts.body_m.size)
                .color(s.on_surface_variant),
            help_icon(
                "Controls how new connections are distributed across bonded adapters. \
                 balanced: least-loaded adapter. round-robin: strict turn-taking. \
                 priority: fill adapters in order. failover: first adapter only. \
                 lowest-latency: best RTT adapter.",
                app
            ),
            pick_list(
                MERGE_POLICIES,
                Some(app.settings.merge_policy.as_str()),
                |p| { Message::MergePolicyPicked(p.to_string()) }
            )
            .width(Length::Fixed(200.0))
            .padding(6)
            .style(t3::pick_list_style(s))
            .menu_style(t3::menu_style(s)),
        ]
        .spacing(10)
        .align_y(iced::Alignment::Center),
        text(
            "balanced (default): every new connection goes to the adapter \
             carrying the least traffic RIGHT NOW — a fat download stops \
             hogging one NIC and the spread evens out by BYTES. round-robin: \
             strict turn-taking per connection (even by connection count, \
             not by bytes). priority: adapters fill in the Adapters-tab \
             order — #1 takes everything until its bandwidth saturates, \
             then the overflow spills to #2, and so on. failover: everything \
             rides the first healthy adapter (spares stay idle). \
             lowest-latency: each connection picks the adapter with the \
             best smoothed (EWMA) RTT. In stream bonding mode (Advanced) \
             the policy also spreads every connection's BYTES across the \
             bonded adapters.",
        )
        .size(ts.body_s.size)
        .color(s.on_surface_variant),
    ]
    .spacing(10);

    // Advanced card (S9: v2rayN + net-merge parity) -------------------------
    fn port_field<'a>(
        s: mt_m3::M3Scheme,
        ts: &mt_m3::M3TypeScale,
        label: &'a str,
        value: u16,
        msg: fn(String) -> Message,
    ) -> iced::widget::Row<'a, Message> {
        row![
            text(label)
                .size(ts.body_m.size)
                .color(s.on_surface_variant)
                .width(Length::Fixed(210.0)),
            text_input("port", &value.to_string())
                .on_input(msg)
                .padding(6)
                .width(Length::Fixed(110.0))
                .style(crate::theme::text_field(s)),
        ]
        .spacing(10)
        .align_y(iced::Alignment::Center)
    }
    /// E69: generic numeric twin of [`port_field`] for the reliability
    /// caps (log rotation bytes/backups, per-listener connection cap).
    fn number_field<'a>(
        s: mt_m3::M3Scheme,
        ts: &mt_m3::M3TypeScale,
        label: &'a str,
        value: u64,
        msg: fn(String) -> Message,
    ) -> iced::widget::Row<'a, Message> {
        row![
            text(label)
                .size(ts.body_m.size)
                .color(s.on_surface_variant)
                .width(Length::Fixed(210.0)),
            text_input("0", &value.to_string())
                .on_input(msg)
                .padding(6)
                .width(Length::Fixed(110.0))
                .style(crate::theme::text_field(s)),
        ]
        .spacing(10)
        .align_y(iced::Alignment::Center)
    }
    let mut port_exclusion_card = column![
        row![
            text("local TCP port reservations")
                .size(ts.body_m.size)
                .color(s.on_surface_variant)
                .width(Length::Fixed(210.0)),
            m3_button(
                if app.checking_tcp_port_ranges {
                    "Checking…"
                } else if app.port_replacement_in_flight {
                    "Applying…"
                } else {
                    "Check reserved ports"
                },
                !app.checking_tcp_port_ranges && !app.port_replacement_in_flight,
                ButtonKind::Outlined,
                Message::CheckExcludedTcpPorts,
                app
            ),
        ]
        .spacing(10)
        .align_y(iced::Alignment::Center),
        text(app.port_exclusion_status.as_deref().unwrap_or(
            "Checks the local Windows SOCKS and HTTP listener ports against TCP ranges reserved by Windows. Applying a replacement re-checks exclusions, the other listener, and whether something already listens on the port before saving.",
        ))
        .size(ts.body_s.size)
        .color(s.on_surface_variant),
    ]
    .spacing(8);
    if let Some(Ok(ranges)) = app.excluded_tcp_port_ranges.as_ref() {
        let range_summary = if ranges.is_empty() {
            "Windows reported no excluded TCP port ranges.".to_string()
        } else {
            format!(
                "Excluded TCP ranges: {}",
                ranges
                    .iter()
                    .map(|range| {
                        if range.start == range.end {
                            range.start.to_string()
                        } else {
                            format!("{}-{}", range.start, range.end)
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        port_exclusion_card = port_exclusion_card.push(secondary_text(app, range_summary));
        for (kind, label, port, combo, input) in [
            (
                LocalPortKind::Socks,
                "SOCKS",
                app.settings.socks_port,
                &app.socks_port_combo,
                &app.socks_port_replacement,
            ),
            (
                LocalPortKind::Http,
                "HTTP",
                app.settings.http_port,
                &app.http_port_combo,
                &app.http_port_replacement,
            ),
        ] {
            let blocked = port != 0 && ranges.iter().any(|range| range.contains(port));
            port_exclusion_card = port_exclusion_card.push(
                text(format!(
                    "{label} listener port {port}: {}",
                    if blocked {
                        "blocked by Windows"
                    } else {
                        "not in an excluded range"
                    }
                ))
                .size(ts.body_s.size)
                .color(if blocked {
                    s.error
                } else {
                    s.on_surface_variant
                }),
            );
            if blocked {
                let on_input = move |value| Message::PortReplacementChanged(kind, value);
                let options = combo_box::ComboBox::new(
                    combo,
                    "Choose or type an unexcluded port",
                    None,
                    move |value| Message::PortReplacementChanged(kind, value),
                )
                .on_input(on_input)
                .padding(6)
                .width(Length::Fixed(250.0));
                port_exclusion_card = port_exclusion_card.push(
                    row![
                        text(format!("Replace {label} port"))
                            .size(ts.body_m.size)
                            .color(s.on_surface_variant)
                            .width(Length::Fixed(210.0)),
                        options,
                        m3_button(
                            if app.checking_tcp_port_ranges || app.port_replacement_in_flight {
                                "Applying…"
                            } else {
                                "Apply"
                            },
                            !input.trim().is_empty()
                                && !app.checking_tcp_port_ranges
                                && !app.port_replacement_in_flight,
                            ButtonKind::Filled,
                            Message::ApplyPortReplacement(kind),
                            app,
                        ),
                    ]
                    .spacing(10)
                    .align_y(iced::Alignment::Center),
                );
            }
        }
    } else if let Some(Err(error)) = app.excluded_tcp_port_ranges.as_ref() {
        port_exclusion_card = port_exclusion_card.push(error_text(
            app,
            format!("Excluded TCP ranges could not be read: {error}"),
        ));
    }
    let bond_mode_row = row![
        text("bonding mode")
            .size(ts.body_m.size)
            .color(s.on_surface_variant)
            .width(Length::Fixed(210.0)),
        help_icon(
            "per-connection: each TCP connection uses one adapter. stream: bytes of every \
             connection are split across ALL selected adapters and re-merged on the server. \
             Requires mt-merge-server daemon on the tunnel server.",
            app
        ),
        pick_list(BOND_MODES, Some(app.settings.bond_mode.as_str()), |m| {
            Message::BondModePicked(m.to_string())
        },)
        .width(Length::Fixed(190.0))
        .padding(6)
        .style(t3::pick_list_style(s))
        .menu_style(t3::menu_style(s)),
    ]
    .spacing(10)
    .align_y(iced::Alignment::Center);
    let log_level_row = row![
        text("engine log level")
            .size(ts.body_m.size)
            .color(s.on_surface_variant)
            .width(Length::Fixed(210.0)),
        help_icon(
            "Controls verbosity of the Xray engine logs. debug: most verbose. info: normal. \
             warn: only warnings. error: only errors. off: no engine logs.",
            app
        ),
        pick_list(LOG_LEVELS, Some(app.settings.log_level.as_str()), |l| {
            Message::LogLevelPicked(l.to_string())
        },)
        .width(Length::Fixed(190.0))
        .padding(6)
        .style(t3::pick_list_style(s))
        .menu_style(t3::menu_style(s)),
    ]
    .spacing(10)
    .align_y(iced::Alignment::Center);
    // E72: tunnel-compression controls (stream bonding only, default
    // OFF). Changes persist immediately (Q2) but do not auto-reconnect:
    // the block shows requested-vs-negotiated state plus a
    // pending-reconnect indicator with "Reconnect now" while the live
    // bond still runs the previous request. The master OFF toggle
    // asks the service to reconnect safely (see set_settings).
    let comp_enabled = app.settings.compression_enabled;
    let comp_status_now = app
        .status
        .as_ref()
        .map(|x| x.compression.clone())
        .unwrap_or_default();
    let comp_connected = app
        .status
        .as_ref()
        .is_some_and(|x| x.state == ServiceState::Connected);
    let comp_pending_reconnect = app.settings.bond_mode == "stream"
        && comp_connected
        && mt_service::compression_pending_reconnect(&app.settings, &comp_status_now);
    let comp_strength_value = app
        .compression_strength_draft
        .unwrap_or(app.settings.compression_strength);
    let comp_requested_line = if comp_enabled {
        // Track E P2: in automatic mode the slider is a remembered
        // manual preference — label it as such, never as effective.
        let strength_note = if app.settings.compression_mode == "automatic" {
            format!(
                "strength {} (applies in manual mode)",
                app.settings.compression_strength
            )
        } else {
            format!(
                "strength {} ({})",
                app.settings.compression_strength,
                compression_strength_band(app.settings.compression_strength)
            )
        };
        format!(
            "requested: {} · {} · {}",
            app.settings.compression_algorithm, app.settings.compression_mode, strength_note
        )
    } else {
        "requested: off".to_string()
    };
    let comp_mode_row: Element<'_> = if comp_enabled {
        row![
            text("compression mode")
                .size(ts.body_m.size)
                .color(s.on_surface_variant)
                .width(Length::Fixed(210.0)),
            help_icon(
                "automatic: each sender adapts its compression level to measured encode cost and link rate. manual: the strength slider's level is fixed.",
                app
            ),
            pick_list(
                COMPRESSION_MODES,
                Some(app.settings.compression_mode.as_str()),
                |m| Message::CompressionModePicked(m.to_string())
            )
            .width(Length::Fixed(190.0))
            .padding(6)
            .style(t3::pick_list_style(s))
            .menu_style(t3::menu_style(s)),
        ]
        .spacing(10)
        .align_y(iced::Alignment::Center)
        .into()
    } else {
        row![
            text("compression mode")
                .size(ts.body_m.size)
                .color(s.on_surface_variant)
                .width(Length::Fixed(210.0)),
            text(format!(
                "{} (enable compression to change)",
                app.settings.compression_mode
            ))
            .size(ts.body_m.size)
            .color(s.on_surface_variant),
        ]
        .spacing(10)
        .align_y(iced::Alignment::Center)
        .into()
    };
    let comp_algorithm_row: Element<'_> = if comp_enabled {
        row![
            text("algorithm")
                .size(ts.body_m.size)
                .color(s.on_surface_variant)
                .width(Length::Fixed(210.0)),
            help_icon(
                "automatic prefers Zstandard. Production v1 approves only Zstandard and LZ4 Frame. Compression negotiates only when the server operator also permits it (mt-merge-server --compression).",
                app
            ),
            pick_list(
                COMPRESSION_ALGORITHMS,
                Some(app.settings.compression_algorithm.as_str()),
                |a| Message::CompressionAlgorithmPicked(a.to_string())
            )
            .width(Length::Fixed(190.0))
            .padding(6)
            .style(t3::pick_list_style(s))
            .menu_style(t3::menu_style(s)),
        ]
        .spacing(10)
        .align_y(iced::Alignment::Center)
        .into()
    } else {
        row![
            text("algorithm")
                .size(ts.body_m.size)
                .color(s.on_surface_variant)
                .width(Length::Fixed(210.0)),
            text(format!(
                "{} (enable compression to change)",
                app.settings.compression_algorithm
            ))
            .size(ts.body_m.size)
            .color(s.on_surface_variant),
        ]
        .spacing(10)
        .align_y(iced::Alignment::Center)
        .into()
    };
    let comp_strength_row: Element<'_> = if comp_enabled {
        row![
            text("strength")
                .size(ts.body_m.size)
                .color(s.on_surface_variant)
                .width(Length::Fixed(210.0)),
            slider(0.0..=100.0, f32::from(comp_strength_value), |v| {
                Message::CompressionStrengthDraft(v.round().clamp(0.0, 100.0) as u8)
            })
            .step(1.0_f32)
            .width(Length::Fixed(220.0))
            .on_release(Message::CompressionStrengthCommitted),
            text(format!(
                "{} · {}",
                comp_strength_value,
                compression_strength_band(comp_strength_value)
            ))
            .size(ts.body_m.size)
            .color(s.on_surface_variant),
        ]
        .spacing(10)
        .align_y(iced::Alignment::Center)
        .into()
    } else {
        row![
            text("strength")
                .size(ts.body_m.size)
                .color(s.on_surface_variant)
                .width(Length::Fixed(210.0)),
            text(format!(
                "{} · {} (enable compression to change)",
                comp_strength_value,
                compression_strength_band(comp_strength_value)
            ))
            .size(ts.body_m.size)
            .color(s.on_surface_variant),
        ]
        .spacing(10)
        .align_y(iced::Alignment::Center)
        .into()
    };
    let mut compression_block = column![
        section_heading(app, "Tunnel compression"),
        row![
            toggler(app.settings.compression_enabled)
                .label("compress tunnel traffic (stream bonding)")
                .size(28.0)
                .on_toggle(Message::CompressionToggled)
                .style(t3::switch(s)),
            help_icon(
                "Optional negotiated compression for stream-bonded traffic. Default OFF. Needs the server operator's permission too (mt-merge-server --compression auto|zstd|lz4); either side off means plain traffic. In per-connection mode compression stays inactive.",
                app
            ),
        ]
        .spacing(6)
        .align_y(iced::Alignment::Center),
        secondary_text(
            app,
            "Compresses each bonded block independently before it crosses the tunnel; \
             tiny or incompressible blocks are sent stored, so compression never \
             makes a block grow by more than its 1-byte codec tag. Changes apply \
             at the next connect (or with Reconnect now below)."
        )
        .width(Length::Fill),
        warning_text(
            app,
            "Security warning: compression can leak information through traffic \
             lengths (a compression side channel), even though the tunnel \
             encrypts the bytes. Stored bypass for tiny or incompressible blocks \
             does NOT remove that risk. Only enable compression for workloads \
             you trust on this tunnel, with the server operator's permission.",
        )
        .width(Length::Fill),
        comp_mode_row,
        comp_algorithm_row,
        comp_strength_row,
        secondary_text(app, comp_requested_line.as_str()).width(Length::Fill),
        secondary_text(
            app,
            compression_negotiated_line(&app.settings.bond_mode, &comp_status_now),
        )
        .width(Length::Fill),
        row![m3_button(
            if app.compression_compare_open {
                "Hide codec comparison"
            } else {
                "Show codec comparison"
            },
            true,
            ButtonKind::Outlined,
            Message::CompressionCompareToggled,
            app
        ),]
        .spacing(8)
        .align_y(iced::Alignment::Center),
    ]
    .spacing(8);
    if comp_pending_reconnect {
        compression_block = compression_block
            .push(warning_text(
                app,
                "Reconnect required — the live bond still uses the previous \
                 compression request.",
            ))
            .push(
                row![m3_button(
                    "Reconnect now",
                    comp_connected,
                    ButtonKind::Outlined,
                    Message::ReconnectNow,
                    app
                ),]
                .spacing(8)
                .align_y(iced::Alignment::Center),
            );
    }
    if app.compression_compare_open {
        compression_block = compression_block.push(
            secondary_text(
                app,
                "Zstandard: stronger compression, a little more CPU; the strength \
                 slider caps at level 10 for tunnel block sizes. LZ4 Frame: \
                 faster and lighter, usually less savings; the slider caps at \
                 level 9. Automatic: each sender adapts its level to measured \
                 encode cost and link rate. Manual: the slider level is fixed. \
                 Tiny or incompressible blocks are sent stored.",
            )
            .width(Length::Fill),
        );
    }
    // E75: Web Access Companion card. The master toggle is a REAL control:
    // while OFF the local companion endpoint (127.0.0.1:17451) answers 503
    // master_off to every web-companion request. Preferences persist while
    // OFF. The server-side MCP gateway (127.0.0.1:17450 on the VM, reached
    // through the existing SSH port-forward) is independent of this toggle.
    let wc = &app.settings.web_companion;
    let wc_status_line = if wc.enabled {
        format!(
            "from settings.json: ON · mode {} · backend {} · fallback {}",
            wc.mode,
            wc.backend,
            if wc.allow_fallback { "on" } else { "off" }
        )
    } else {
        "from settings.json: OFF — the companion endpoint refuses all web-companion requests (the server MCP gateway stays up)".to_string()
    };
    let wc_mode_row = row![
        text("companion mode")
            .size(ts.body_m.size)
            .color(s.on_surface_variant)
            .width(Length::Fixed(210.0)),
        help_icon(
            "auto: requests go through the benchmark-ranked fallback ladder. \
             manual: only the selected backend is used (plus the fallback \
             ladder when allowed below). Saved even while the toggle is OFF.",
            app
        ),
        pick_list(
            mt_service::WEB_COMPANION_MODES,
            Some(wc.mode.as_str()),
            |m| Message::WebCompanionModePicked(m.to_string())
        )
        .width(Length::Fixed(190.0))
        .padding(6)
        .style(t3::pick_list_style(s))
        .menu_style(t3::menu_style(s)),
    ]
    .spacing(10)
    .align_y(iced::Alignment::Center);
    let wc_backend_row: Element<'_> = if wc.mode == "auto" {
        row![
            text("backend")
                .size(ts.body_m.size)
                .color(s.on_surface_variant)
                .width(Length::Fixed(210.0)),
            text(format!(
                "{} (auto uses the ranked ladder — switch to manual to pin one)",
                wc.backend
            ))
            .size(ts.body_m.size)
            .color(s.on_surface_variant),
        ]
        .spacing(10)
        .align_y(iced::Alignment::Center)
        .into()
    } else {
        row![
            text("backend")
                .size(ts.body_m.size)
                .color(s.on_surface_variant)
                .width(Length::Fixed(210.0)),
            help_icon(
                "The single backend used in manual mode. All nine candidates were \
                 evaluated on owner-controlled fixtures (Execution 75 report); \
                 copyleft-licensed ones run as separate services, never bundled.",
                app
            ),
            pick_list(
                mt_service::WEB_COMPANION_BACKENDS,
                Some(wc.backend.as_str()),
                |b| Message::WebCompanionBackendPicked(b.to_string())
            )
            .width(Length::Fixed(190.0))
            .padding(6)
            .style(t3::pick_list_style(s))
            .menu_style(t3::menu_style(s)),
        ]
        .spacing(10)
        .align_y(iced::Alignment::Center)
        .into()
    };
    let wc_fallback_row: Element<'_> = if wc.mode == "manual" {
        row![
            toggler(wc.allow_fallback)
                .label("allow ranked fallback after the selected backend")
                .size(28.0)
                .on_toggle(Message::WebCompanionFallbackToggled)
                .style(t3::switch(s)),
            help_icon(
                "When ON and the selected backend hits an infrastructure or \
                 implementation failure, the next healthy ranked backend is tried. \
                 Destination denials and rate-limits are terminal and are NEVER \
                 retried on another backend.",
                app
            ),
        ]
        .spacing(6)
        .align_y(iced::Alignment::Center)
        .into()
    } else {
        row![].into()
    };
    let mut web_companion_block = column![
        section_heading(app, "Web Access Companion"),
        row![
            toggler(wc.enabled)
                .label("enable web access companion (loopback only)")
                .size(28.0)
                .on_toggle(Message::WebCompanionToggled)
                .style(t3::switch(s)),
            help_icon(
                "Default OFF. While ON, a local authenticated endpoint \
                 (127.0.0.1:17451) proxies MCP web-retrieval calls to the \
                 gateway on the tunnel server (127.0.0.1:17450 via the SSH \
                 port-forward). While OFF it returns 503. Ordinary \
                 SOCKS/VLESS/REALITY traffic is never affected.",
                app
            ),
        ]
        .spacing(6)
        .align_y(iced::Alignment::Center),
        secondary_text(app, wc_status_line.as_str()).width(Length::Fill),
        wc_mode_row,
        wc_backend_row,
        wc_fallback_row,
        row![
            m3_button(
                if app.web_companion_compare_open {
                    "Hide backend comparison"
                } else {
                    "Show backend comparison"
                },
                true,
                ButtonKind::Outlined,
                Message::WebCompanionCompareToggled,
                app
            ),
            m3_button(
                "Restore companion defaults",
                true,
                ButtonKind::Outlined,
                Message::WebCompanionDefaultsRestored,
                app
            ),
        ]
        .spacing(8)
        .align_y(iced::Alignment::Center),
    ]
    .spacing(8);
    if app.web_companion_compare_open {
        // Static evaluation summary (Execution 75 §8): license + deployment
        // rule. Benchmark ranks live on the server gateway (/admin/backends).
        let mut table = column![].spacing(4);
        table = table.push(
            row![
                text("backend")
                    .width(Length::Fixed(130.0))
                    .size(ts.body_s.size)
                    .color(s.on_surface_variant),
                text("license")
                    .width(Length::Fixed(190.0))
                    .size(ts.body_s.size)
                    .color(s.on_surface_variant),
                text("deployment rule")
                    .size(ts.body_s.size)
                    .color(s.on_surface_variant),
            ]
            .spacing(10),
        );
        for (id, license, rule) in WEB_COMPANION_BACKEND_INFO {
            table = table.push(
                row![
                    text(id).width(Length::Fixed(130.0)).size(ts.body_s.size),
                    text(license)
                        .width(Length::Fixed(190.0))
                        .size(ts.body_s.size)
                        .color(s.on_surface_variant),
                    text(rule).size(ts.body_s.size).color(s.on_surface_variant),
                ]
                .spacing(10),
            );
        }
        web_companion_block = web_companion_block.push(table);
    }
    let advanced = column![
        section_heading(app, "Advanced"),
        secondary_text(app, "mux stays OFF by design — it would collapse bonding into one stream per link"),
        port_field(s, &ts, "SOCKS port (0 = ephemeral)", app.settings.socks_port, Message::SocksPortChanged),
        port_field(s, &ts, "HTTP port (0 = ephemeral)", app.settings.http_port, Message::HttpPortChanged),
        port_exclusion_card,
        port_field(s, &ts, "server merge port (stream mode)", app.settings.merge_port, Message::MergePortChanged),
        bond_mode_row,
        text(
            "per-connection (default): each TCP connection rides ONE adapter, \
             connections are spread by the merge policy. stream: the BYTES of \
             every connection are split across ALL ticked adapters at once and \
             re-merged by mt-merge-server on the tunnel server — one download \
             uses every NIC simultaneously. In stream mode the merge policy \
             drives the frame scheduler too: balanced spreads frames by live \
             adapter backpressure (fast NICs take more), priority fills the \
             Adapters-tab order. Needs the merge daemon (setup script in the \
             release zip, port below) plus an Xray finalRules allow for that \
             port on the server (re-run server/setup-xray-reality.sh); falls \
             back to per-connection with a log line when it is unreachable.",
        )
        .size(ts.body_s.size)
        .color(s.on_surface_variant),
        log_level_row,
        // E69 reliability caps: engine-log rotation (per engine log
        // file) and the per-listener connection cap (0 = unlimited).
        number_field(s, &ts, "engine log max bytes (0 = 10 MiB)", app.settings.engine_log_max_bytes, Message::EngineLogMaxChanged),
        number_field(s, &ts, "engine log backups kept (max 16)", u64::from(app.settings.engine_log_retained), Message::EngineLogRetainedChanged),
        number_field(s, &ts, "max conns / listener (0 = ∞)", u64::from(app.settings.listener_max_conns), Message::ListenerMaxConnsChanged),
        compression_block,
        web_companion_block,
        row![
            toggler(app.settings.allow_lan)
                .label("allow LAN clients (bind 0.0.0.0 — exposes the proxy)")
                .size(28.0)
                .on_toggle(Message::AllowLanToggled)
                .style(t3::switch(s)),
            help_icon(
                "When ON, the SOCKS/HTTP proxy binds to 0.0.0.0 allowing other devices on \
                 the local network to use this machine as a proxy gateway. SECURITY RISK: \
                 exposes your tunnel to the local network. Use only on trusted networks.",
                app
            ),
        ]
        .spacing(6)
        .align_y(iced::Alignment::Center),
        row![
            text("latency test target")
                .size(ts.body_m.size)
                .color(s.on_surface_variant)
                .width(Length::Fixed(210.0)),
            help_icon(
                "Host:port used for latency checks (e.g., 8.8.8.8:53 or cloudflare.com:443). \
                 The app measures round-trip time to this target to evaluate adapter health.",
                app
            ),
            text_input("host:port", &app.settings.probe_target)
                .on_input(Message::ProbeTargetChanged)
                .padding(6)
                .width(Length::Fill)
                .style(t3::text_field(s)),
        ]
        .spacing(10)
        .align_y(iced::Alignment::Center),
        row![
            text("exit probe URL")
                .size(ts.body_m.size)
                .color(s.on_surface_variant)
                .width(Length::Fixed(210.0)),
            help_icon(
                "HTTP endpoint that returns the client's public IP (e.g., https://api.ipify.org). \
                 Used by the 'Check exit IP' button to verify the tunnel's egress IP.",
                app
            ),
            text_input("http://host/path", &app.settings.exit_probe_url)
                .on_input(Message::ExitUrlChanged)
                .padding(6)
                .width(Length::Fill)
                .style(t3::text_field(s)),
        ]
        .spacing(10)
        .align_y(iced::Alignment::Center),
        row![
            text("speed test URL")
                .size(ts.body_m.size)
                .color(s.on_surface_variant)
                .width(Length::Fixed(210.0)),
            help_icon(
                "HTTP endpoint serving a test file for download speed measurement (e.g., \
                 a 10MB file on a fast CDN). The app downloads this file to measure throughput.",
                app
            ),
            text_input("http://host/path", &app.settings.speed_test_url)
                .on_input(Message::SpeedUrlChanged)
                .padding(6)
                .width(Length::Fill)
                .style(t3::text_field(s)),
        ]
        .spacing(10)
        .align_y(iced::Alignment::Center),
        row![
            text("upload test URL")
                .size(ts.body_m.size)
                .color(s.on_surface_variant)
                .width(Length::Fixed(210.0)),
            help_icon(
                "HTTP endpoint accepting POST requests for upload speed measurement. \
                 The app uploads random data to this endpoint to measure upstream throughput.",
                app
            ),
            text_input("http://host/path", &app.settings.speed_test_upload_url)
                .on_input(Message::SpeedUploadUrlChanged)
                .padding(6)
                .width(Length::Fill)
                .style(t3::text_field(s)),
        ]
        .spacing(10)
        .align_y(iced::Alignment::Center),
        secondary_text(app, "stream mode splits every connection's bytes across the bonded adapters and merges them on the server (needs the mt-merge-server daemon and an Xray finalRules allow for the merge port on the server — re-run server/setup-xray-reality.sh; falls back to per-connection when unreachable)"),
    ]
    .spacing(10);

    // Startup card ---------------------------------------------------------
    let startup = column![
        section_heading(app, "Startup"),
        row![
            toggler(app.settings.autostart)
                .label("start with the system")
                .size(28.0)
                .on_toggle(Message::AutostartToggled)
                .style(t3::switch(s)),
            help_icon(
                "When enabled, MultiTunnel launches automatically on user login. \
                 On Windows, this creates a Run key entry. The app starts minimized to tray \
                 if 'keep running in the tray when closed' is also enabled.",
                app
            ),
        ]
        .spacing(6)
        .align_y(iced::Alignment::Center),
    ]
    .spacing(10);

    // Window & tray card (S15, D25; S16 adds always-on-top) -----------------
    let window_tray = column![
        section_heading(app, "Window & tray"),
        row![
            toggler(app.settings.close_to_tray)
                .label("keep running in the tray when closed")
                .size(28.0)
                .on_toggle(Message::CloseToTrayToggled)
                .style(t3::switch(s)),
            help_icon(
                "When ON, clicking the window close button hides the window to the system tray \
                 instead of exiting. The tunnel keeps running. Left-click the tray icon to \
                 reopen; right-click for Quick Settings. Windows only.",
                app
            ),
        ]
        .spacing(6)
        .align_y(iced::Alignment::Center),
        row![
            toggler(app.settings.always_on_top)
                .label("keep the window always on top")
                .size(28.0)
                .on_toggle(Message::AlwaysOnTopToggled)
                .style(t3::switch(s)),
            help_icon(
                "When ON, the MultiTunnel window stays above all other windows. Also toggleable \
                 from the title bar's right-click menu. Useful for monitoring the connection \
                 while working in other applications.",
                app
            ),
        ]
        .spacing(6)
        .align_y(iced::Alignment::Center),
        text(
            "on: the ✕ button hides the window into the tray icon — the \
             tunnel keeps running; left-click the icon to reopen, \
             right-click it for Quick Settings (connect, servers, exit). \
             off (default): closing really closes. Windows only — on other \
             platforms the window minimizes instead, so it stays reachable.",
        )
        .size(ts.body_s.size)
        .color(s.on_surface_variant),
        text(
            "on: the window floats above all other windows. Also \
             switchable from the title bar's right-click menu. off \
             (default): normal window stacking.",
        )
        .size(ts.body_s.size)
        .color(s.on_surface_variant),
    ]
    .spacing(10);

    // Diagnostics card (S19; S22: the folder button works in every state)
    // ----------------------------------------------------------
    let diag_caption = match &app.diag_path {
        Some(p) => format!("currently writing: {p}"),
        None => "the file is created when the mode turns on (its path also lands \
                 in the Logs tab)"
            .to_string(),
    };
    let diagnostics_card = column![
        section_heading(app, "Diagnostics"),
        row![
            toggler(app.settings.diagnostics)
                .label("diagnostics mode (verbose support log)")
                .size(28.0)
                .on_toggle(Message::DiagnosticsToggled)
                .style(t3::switch(s)),
            help_icon(
                "When ON, creates a timestamped log file per session with connection lifecycle \
                 events, engine output (log level forced to debug), link health, and a redacted \
                 settings/profile summary. Useful for troubleshooting connection issues. \
                 Files are stored in the log folder (accessible via 'Open log folder').",
                app
            ),
        ]
        .spacing(6)
        .align_y(iced::Alignment::Center),
        text(
            "on: one timestamped file per session in the log folder collects \
             connection lifecycle events, engine output (log level forced to \
             debug), link health and a redacted settings/profile summary — \
             paste it into a chat for connection-issue analysis. off: the file \
             stops growing but stays on disk.",
        )
        .size(ts.body_s.size)
        .color(s.on_surface_variant),
        secondary_text(app, diag_caption),
        m3_button(
            "Open log folder",
            true,
            ButtonKind::Outlined,
            Message::OpenLogsFolder,
            app
        ),
        metadata_text(
            app,
            "opens the log folder itself — works whether the mode is on or off"
        ),
    ]
    .spacing(10);

    // S23: reset-to-defaults card (two-click confirm; destructive, so
    // ErrorText styling + an explicit scope caption).
    // --------------------------------------------------------------
    let (reset_label, reset_enabled) = if app.reset_armed {
        ("click again to confirm the reset", true)
    } else {
        ("Reset all settings to defaults", true)
    };
    let reset_card = column![
        section_heading(app, "Reset"),
        m3_button(
            reset_label,
            reset_enabled,
            ButtonKind::ErrorText,
            Message::ResetSettingsPressed,
            app
        ),
        text(
            "restores every setting on this screen (theme, network, \
             advanced, window behavior) to its stock value — ports back to \
             10808/10809, policy back to balanced, adapters back to the \
             single unpinned link. Your SERVERS and ROUTING RULES are not \
             part of the reset. The button asks for a second click before \
             it does anything.",
        )
        .size(ts.body_s.size)
        .color(s.on_surface_variant),
    ]
    .spacing(10);

    // --- UI-D: settings import/export card -------------------------------
    let io_busy = app.settings_dialog_busy || app.settings_import_busy;
    let mut ie_card = column![
        section_heading(app, "Import / Export"),
        text(
            "Portable JSON with a versioned header and an explicit field list. \
             Server credentials live in the profile store and are never part of \
             this file; machine-specific adapter bindings are excluded too.",
        )
        .size(ts.body_s.size)
        .color(s.on_surface_variant),
        row![
            m3_button(
                if app.settings_dialog_busy {
                    "Exporting…"
                } else {
                    "Export settings…"
                },
                !app.settings_dialog_busy,
                ButtonKind::Tonal,
                Message::ExportSettings,
                app
            ),
            m3_button(
                if app.settings_dialog_busy {
                    "Opening…"
                } else {
                    "Import settings…"
                },
                !io_busy,
                ButtonKind::Outlined,
                Message::ImportSettings,
                app
            ),
        ]
        .spacing(8)
        .align_y(iced::Alignment::Center),
    ]
    .spacing(10);

    if let Some(result) = &app.export_settings_result {
        let (banner, color) = match result {
            Ok(message) => (message.clone(), s.on_surface_variant),
            Err(error) => (format!("settings import/export failed: {error}"), s.error),
        };
        ie_card = ie_card.push(text(banner).size(ts.body_s.size).color(color));
    }

    if let Some(preview) = &app.settings_import_preview {
        let changed = if preview.changed_fields.is_empty() {
            "none — the file matches the current settings".to_string()
        } else {
            preview.changed_fields.join(", ")
        };
        let mut review = column![
            card_heading(app, "Import preview — confirm before anything is written"),
            secondary_text(app, format!("file: {}", preview.path)),
            text(format!(
                "exported {} by MultiTunnel {} (schema {})",
                preview.exported_at, preview.app_version, preview.schema_version
            ))
            .size(ts.body_s.size)
            .color(s.on_surface_variant),
            text(format!("changed fields: {changed}"))
                .size(ts.body_s.size)
                .color(s.on_surface),
            secondary_text(
                app,
                "adapter bindings are machine-specific and stay unchanged"
            ),
        ]
        .spacing(4);
        for warning in &preview.warnings {
            review = review.push(warning_text(app, format!("warning: {warning}")));
        }
        let can_apply = !app.settings_import_busy && !preview.changed_fields.is_empty();
        review = review.push(
            row![
                m3_button(
                    if app.settings_import_busy {
                        "Applying…"
                    } else {
                        "Apply import"
                    },
                    can_apply,
                    ButtonKind::Filled,
                    Message::SettingsImportConfirmed,
                    app
                ),
                m3_button(
                    "Cancel",
                    !app.settings_import_busy,
                    ButtonKind::Text,
                    Message::SettingsImportCancelled,
                    app
                ),
            ]
            .spacing(8)
            .align_y(iced::Alignment::Center),
        );
        ie_card = ie_card.push(
            container(review)
                .padding(10)
                .style(t3::card(s, s.surface_container_high)),
        );
    }

    let mut col = column![
        container(appearance)
            .padding(16)
            .style(t3::card(s, s.surface_container_low))
            .width(Length::Fill),
        container(automatic_reconnection)
            .padding(16)
            .style(t3::card(s, s.surface_container_low))
            .width(Length::Fill),
        container(network)
            .padding(16)
            .style(t3::card(s, s.surface_container_low))
            .width(Length::Fill),
        container(advanced)
            .padding(16)
            .style(t3::card(s, s.surface_container_low))
            .width(Length::Fill),
        container(startup)
            .padding(16)
            .style(t3::card(s, s.surface_container_low))
            .width(Length::Fill),
        container(window_tray)
            .padding(16)
            .style(t3::card(s, s.surface_container_low))
            .width(Length::Fill),
        container(diagnostics_card)
            .padding(16)
            .style(t3::card(s, s.surface_container_low))
            .width(Length::Fill),
        container(ie_card)
            .padding(16)
            .style(t3::card(s, s.surface_container_low))
            .width(Length::Fill),
        container(reset_card)
            .padding(16)
            .style(t3::card(s, s.surface_container_low))
            .width(Length::Fill),
    ]
    .spacing(12);

    if let Some(t) = &app.settings_status {
        col = col.push(secondary_text(app, t.clone()));
    }

    scaffold(app, "Settings", col.into())
}

// ---------------------------------------------------------------------------
// Logs
// ---------------------------------------------------------------------------

/// Logs screen (S17, D27): fixed toolbar + a dedicated viewport that owns
/// the page's scrolling, with floating top/bottom jump buttons and an
/// autoscroll-to-bottom toggle. The toolbar (level filter, autoscroll,
/// Clear) stays put — only the log lines scroll.
///
/// The scrollable's id is shared with `App::update` (programmatic jumps +
/// autoscroll re-anchoring on every fresh line while the toggle is on).
pub fn logs_scroll_id() -> scrollable::Id {
    scrollable::Id::new("logs-lines")
}

pub fn logs(app: &App) -> Element<'_> {
    use crate::explorer::Control;
    if app.explorer.visible {
        return activity_view(app);
    }
    let s = app.theme.scheme;
    let ts = app.theme.ts;

    let filter = pick_list(LogFilter::LABELS, Some(app.log_filter.label()), |l| {
        Message::LogFilterPicked(l.to_string())
    })
    .width(Length::Fixed(150.0))
    .padding(6)
    .style(t3::pick_list_style(s))
    .menu_style(t3::menu_style(s));

    // S17: the autoscroll toggle doubles as its own state indicator —
    // Tonal (filled) while following the tail, quiet Text while off.
    let (auto_label, auto_kind) = if app.logs_autoscroll {
        ("Auto-scroll: on", ButtonKind::Tonal)
    } else {
        ("Auto-scroll: off", ButtonKind::Text)
    };

    let toolbar = {
        let mut controls = column![row![
            text("level:")
                .size(ts.body_m.size)
                .color(s.on_surface_variant),
            filter,
            horizontal_space().width(Length::Fill),
            m3_button(
                auto_label,
                true,
                auto_kind,
                Message::LogsAutoscrollToggled,
                app,
            ),
            m3_button("Clear", true, ButtonKind::Text, Message::LogsCleared, app),
            m3_button("Copy", true, ButtonKind::Text, Message::CopyLogs, app),
            m3_button(
                if app.logs_export_busy {
                    "Exporting…"
                } else {
                    "Export Logs…"
                },
                !app.logs_export_busy,
                ButtonKind::Tonal,
                Message::ExportLogs,
                app,
            ),
        ]
        .spacing(8)
        .align_y(iced::Alignment::Center)]
        .spacing(4);
        if let Some(result) = &app.export_logs_result {
            let (banner, color) = match result {
                Ok(message) => (message.clone(), s.on_surface_variant),
                Err(error) => (format!("log copy/export failed: {error}"), s.error),
            };
            controls = controls.push(text(banner).size(ts.body_s.size).color(color));
        }
        controls
    };

    let mut lines = column![].spacing(2);
    let mut visible = 0usize;
    for line in app.logs.iter().filter(|l| app.log_filter.matches(l)) {
        visible += 1;
        let color = if line.starts_with("ERROR") {
            s.error
        } else if line.starts_with("WARN") {
            s.tertiary
        } else {
            s.on_surface_variant
        };
        lines = lines.push(
            text(line.clone())
                .size(ts.body_s.size)
                .color(color)
                .width(Length::Fill),
        );
    }
    if visible == 0 {
        let msg = if app.logs.is_empty() {
            empty_state(app, empty_states::no_logs())
        } else {
            empty_state(app, empty_states::no_logs_filtered())
        };
        lines = lines.push(msg);
    }

    // The viewport: the ONLY scrollable on this screen (the page itself is
    // fixed via scaffold_fixed), so wheel/keys always move the log lines.
    let viewport = scrollable(
        container(lines)
            .width(Length::Fill)
            // Right padding keeps the newest line clear of the floating
            // jump buttons anchored over the same corner.
            .padding(Padding::new(2.0).right(8.0)),
    )
    .id(logs_scroll_id())
    .width(Length::Fill)
    .height(Length::Fill);

    // S17: floating navigation — top/bottom jumps overlaid on the
    // viewport's bottom-right corner. The anchor is a PLAIN container
    // (non-interactive): wheel events and clicks between the buttons pass
    // straight through to the scrollable beneath; only the two buttons
    // capture. Same ↑/↓ glyphs as the adapter reorder controls.
    let jump = |glyph: &'static str, msg: Message| {
        button(text(glyph).size(ts.body_m.size))
            .style(t3::tonal_button(s))
            .padding(Padding::new(4.0).left(12.0).right(12.0))
            .on_press(msg)
    };
    let floating = container(
        column![
            jump("↑", Message::LogsScrollTop),
            jump("↓", Message::LogsScrollBottom),
        ]
        .spacing(6),
    )
    .padding(Padding::new(6.0))
    .style(t3::card(s, s.surface_container_high));
    // RIG FINDING (S17): anchored flush to the corner, the card sat inside
    // the scrollable's scrollbar hit zone (iced grabs a margin around the
    // rail) — the rail swallowed the button clicks. Stand off the right
    // edge by more than the rail+grab width so the buttons own their
    // pixels; keep the bottom inset modest (the corner reads best).
    let overlay = container(floating)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(iced::Alignment::End)
        .align_y(iced::Alignment::End)
        .padding(Padding::new(0.0).right(26.0).bottom(4.0));

    let viewport = stack![viewport].push(overlay);

    let card = container(
        column![
            toolbar,
            vertical_space().height(Length::Fixed(6.0)),
            viewport
        ]
        .width(Length::Fill)
        .height(Length::Fill),
    )
    .padding(16)
    .style(t3::card(s, s.surface_container_lowest))
    .width(Length::Fill)
    .height(Length::Fill);

    scaffold_fixed(
        app,
        "Logs",
        column![
            m3_button(
                "View activity",
                true,
                ButtonKind::Tonal,
                Message::Activity(Control::Show(true)),
                app
            ),
            card
        ]
        .spacing(6)
        .into(),
    )
}

fn activity_view(app: &App) -> Element<'_> {
    use crate::explorer::{self, Control::*, FILTERS, GROUPS, SORTS, TIMES};
    let e = &app.explorer;
    let colors = traffic(app.theme.scheme);
    let btn = |label: &str, c| m3_button(label, true, ButtonKind::Tonal, Message::Activity(c), app);
    let mut body=column![
        row![btn("Diagnostics",Show(false)),btn(if e.paused{"Resume"}else{"Pause"},Pause),btn("Clear activity",Clear),btn("Copy filtered",Export)].spacing(6),
        secondary_text(app,format!("{} retained · {} dropped · Memory only. Clear removes retained activity. Counts are relay payload at close.",e.snapshot.rows.len(),e.snapshot.dropped)),
        row![text_input("App, host, route, status or port:443",&e.query).on_input(|s|Message::Activity(Search(s))).padding(7).width(Length::Fill),pick_list(TIMES,Some(TIMES[e.time]),|v|Message::Activity(Time(v))),btn("Reset",Reset)].spacing(6),
        row![text("Group"),pick_list(GROUPS,Some(GROUPS[e.group]),|v|Message::Activity(Group(v))),text("then"),pick_list(GROUPS,Some(GROUPS[e.then]),|v|Message::Activity(Then(v))),btn(if e.all{"Collapse all"}else{"Expand all"},All(!e.all))].spacing(6),
        row![text("Sort"),pick_list(SORTS,Some(SORTS[e.sort]),|v|Message::Activity(Sort(v))),text("Status"),pick_list(FILTERS,Some(FILTERS[e.filter]),|v|Message::Activity(Filter(v))),btn(if e.ascending{"Ascending"}else{"Descending"},Reverse)].spacing(6)
    ].spacing(8);
    let groups = e.groups();
    let mut lines = Vec::new();
    for g in &groups {
        lines.push((g, None));
        if e.all ^ e.expanded.contains(&g.name) {
            for r in &g.rows {
                lines.push((g, Some(r)));
            }
        }
    }
    if lines.is_empty() {
        body = body.push(text("No matching connections."))
    }
    let page = e.page.min(lines.len().saturating_sub(1) / 32);
    let pages = lines.len().div_ceil(32).max(1);
    body = body.push(
        row![
            btn("Previous", Page(page.saturating_sub(1))),
            text(format!("{} / {}", page + 1, pages)),
            btn("Next", Page((page + 1).min(pages - 1)))
        ]
        .spacing(8),
    );
    for (g, detail) in lines.into_iter().skip(page * 32).take(32) {
        if let Some(r) = detail {
            body = body.push(
                column![
                    primary_text(
                        app,
                        format!(
                            "{} · {} · port {} · {}",
                            if r.attribution == mt_service::activity::Attribution::Observed {
                                format!("{} (observed)", explorer::app(r))
                            } else {
                                explorer::app(r).to_string()
                            },
                            r.host,
                            r.port,
                            r.protocol
                        )
                    ),
                    secondary_text(
                        app,
                        format!(
                            "{} · {} · {} ms · {} · session {} / #{} · ↓ {} B ↑ {} B",
                            r.route,
                            r.status.label(),
                            r.elapsed_ms,
                            crate::settings_io::format_timestamp_ms(r.started.saturating_mul(1000)),
                            r.session,
                            r.id,
                            r.down,
                            r.up
                        )
                    ),
                    secondary_text(
                        app,
                        format!(
                            "{} · {} · {}",
                            r.adapter.as_deref().unwrap_or("Adapter unavailable"),
                            r.profile.as_deref().unwrap_or("No profile"),
                            if r.host.parse::<std::net::IpAddr>().is_ok() {
                                "IP target"
                            } else {
                                "Destination IP unavailable"
                            }
                        )
                    ),
                    btn("Copy safe summary", Copy(r.id))
                ]
                .spacing(5),
            );
        } else {
            let r = &g.rows[0];
            let name = if e.group == 0 {
                format!(
                    "{} · {} · {} · {}",
                    explorer::app(r),
                    r.host,
                    r.port,
                    r.status.label()
                )
            } else {
                g.name.clone()
            };
            body = body.push(
                container(
                    column![
                        button(text(name))
                            .on_press(Message::Activity(Expand(g.name.clone())))
                            .style(t3::tonal_button(app.theme.scheme)),
                        secondary_text(
                            app,
                            format!(
                                "{} connections · {} active · {} completed · {} failed · {} to {}",
                                g.rows.len(),
                                g.active,
                                g.rows.len() - g.active - g.failed,
                                g.failed,
                                crate::settings_io::format_timestamp_ms(g.first * 1000),
                                crate::settings_io::format_timestamp_ms(g.last * 1000)
                            )
                        ),
                        row![
                            text(format!("↓ {} B", g.down)).color(colors.down),
                            text(format!("↑ {} B", g.up)).color(colors.up)
                        ]
                        .spacing(14)
                    ]
                    .spacing(4),
                )
                .padding(10)
                .width(Length::Fill)
                .style(t3::card(
                    app.theme.scheme,
                    app.theme.scheme.surface_container_low,
                )),
            );
        }
    }
    scaffold(app, "Network activity", body.into())
}

#[cfg(all(test, feature = "mock"))]
mod tests {
    use super::*;
    use crate::{Fixture, Flags, MockService};
    use std::sync::Arc;

    #[tokio::test]
    async fn status_empty_fixture_shows_adapter_setup_instead_of_traffic_instructions() {
        let flags = Flags {
            fixture: Fixture::NoAdapters,
            ..Flags::default()
        };
        let app = App::init_async(Arc::new(MockService::new_no_adapters()), flags).await;
        let config = status_empty_state(&app, app.status.as_ref()).unwrap();
        assert_eq!(config.title, "No network adapters available");
        assert_eq!(
            config.hint,
            Some("Connect a network adapter, then open Adapters to refresh the list.")
        );
        assert!(matches!(
            config.action,
            Some(("Open Adapters", Message::Screen(Screen::Adapters)))
        ));
        drop(status(&app));

        assert!(status_empty_state(&app, None).is_none());
        let mut snapshot = app.status.clone().unwrap();
        snapshot.state = ServiceState::Connecting;
        assert!(status_empty_state(&app, Some(&snapshot)).is_none());
    }

    #[tokio::test]
    async fn status_empty_fixture_does_not_replace_default_or_nonempty_status() {
        let app = App::init_async(Arc::new(MockService::new()), Flags::default()).await;
        assert!(status_empty_state(&app, app.status.as_ref()).is_none());
        drop(status(&app));

        let flags = Flags {
            fixture: Fixture::NoAdapters,
            ..Flags::default()
        };
        let app = App::init_async(Arc::new(MockService::new()), flags).await;
        assert!(status_empty_state(&app, app.status.as_ref()).is_none());

        let app = App::init_async(Arc::new(MockService::new_no_adapters()), Flags::default()).await;
        assert!(status_empty_state(&app, app.status.as_ref()).is_none());
    }
}
