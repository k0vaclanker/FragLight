// Match dossier: everything else a .dem can tell (score, server, crosshairs, stats that neither the game
// nor a regular parse shows), from core::demo::info. Clicking a player shows their
// moments below. FACEIT levels next to names need a Data API key in Settings; the FACEIT tab is the
// match from faceit.com.
use crate::{App, H, Msg, blocking, ca, col, fade, home, mix, white};
use crate::{ACC, DIM, HEAD, UI_B, LINE, LINE_HI, MONO, MONO_B, RED, TEAL, TEXT, UI_M, WARN};
use clipforge_core::{card, demo};
use iced::widget::{Space, column, container, mouse_area, row, space, text};
use iced::{Background, Border, Color, Element, Length, Padding, Task, mouse};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Instant;

const CT: u32 = 0x7fb2ff;
const T: u32 = WARN;

const HV_SEC: u32 = 10; // +i
const HV_VIEW: u32 = 20; // +i
const HV_ROOM: u32 = 30;
const HV_CARD: u32 = 31;
const HV_RETRY: u32 = 32;
const HV_CARD_SAVE: u32 = 33;
const HV_CARD_COPY: u32 = 34;
const HV_CARD_CLOSE: u32 = 35;
const HV_ROW: u32 = 100; // +i
const HV_XHAIR: u32 = 200; // +i

const SECTIONS: [&str; 5] = ["Players", "Facts", "Chat", "Server", "FACEIT"];
const VIEWS: [&str; 4] = ["Overview", "Entries", "Clutches", "Grenades"];

/// Players tab columns: key, header, hint (translated where they're drawn)
const COLS: [(&str, &str, &str); 10] = [
    ("kda", "K / D / A", ""),
    ("adr", "ADR", "Average damage per round."),
    ("hs", "HS%", "Share of kills that were headshots."),
    ("accuracy", "Accuracy", "How many gun shots hit an enemy. Shotguns count every pellet separately."),
    ("strafe", "Counter-strafe", "Share of rifle and sniper shots fired almost standing still (under 34% of max speed). Shows whether the player kills momentum before shooting."),
    ("ttk", "TTK", "Average time from the first hit on an enemy to their death. One-taps count as 0 ms."),
    ("open", "Opening duels", "First kills of the round / first deaths of the round."),
    ("dist", "Distance", "How many meters the player covered in the match (only while alive)."),
    ("ping", "Ping", "Average ping to the server over the match."),
    ("xhair", "Crosshair", "The player's crosshair code, click to copy. In CS2: Settings → Game → Crosshair → Import."),
];

#[derive(Debug, Clone)]
pub enum ZMsg {
    Sec(u8),
    View(u8),
    Copy(String),
    /// FACEIT levels of the demo's players: demo path and the response
    Levels(String, Result<HashMap<String, (u64, u64)>, String>),
    /// FACEIT match by id
    Match(String, Result<Box<Value>, String>),
    Room(String),
    /// retry the FACEIT match request after an error
    Retry,
    /// player card: draw, ready, save, copy, close
    Card,
    CardReady(Result<std::sync::Arc<(card::Card, String)>, String>),
    CardSave,
    CardSaved(Option<Result<String, String>>),
    CardCopy,
    CardClose,
}

#[derive(Default)]
pub struct DzUi {
    sec: u8,
    view: u8,
    copied: Option<(String, Instant)>,
    levels_err: Option<String>,
    /// FACEIT matches while the app is open (a finished match doesn't change)
    matches: HashMap<String, Result<Value, String>>,
    loading: Option<String>,
    /// open player card: image, file name, preview
    pub(crate) card: Option<(std::sync::Arc<(card::Card, String)>, iced::widget::image::Handle)>,
    card_busy: bool,
    card_msg: String,
    /// dev: CLIPFORGE_CARD=1 opens the card as soon as the dossier is ready
    dev_card: bool,
}

impl DzUi {
    /// Dev: CLIPFORGE_DZ=N opens dossier tab N
    pub fn dev(&mut self) {
        if let Some(n) = std::env::var("CLIPFORGE_DZ").ok().and_then(|v| v.parse().ok()) {
            self.sec = n;
        }
        self.dev_card = std::env::var("CLIPFORGE_CARD").is_ok();
    }
}

fn num(v: &Value) -> String {
    match v.as_f64() {
        Some(f) if f.fract() == 0.0 => format!("{}", f as i64),
        Some(f) => format!("{f:.1}"),
        None => "-".into(),
    }
}

fn weapon(w: &str) -> String {
    let w = w.strip_suffix("_silencer").map_or_else(|| w.to_string(), |s| format!("{s}-S"));
    w.to_uppercase()
}

fn fmt_dur(s: u64) -> String {
    t!("{m} min {s} s", m = s / 60, s = format!("{:02}", s % 60))
}

fn faceit_color(l: u64) -> Color {
    col(if l >= 10 {
        0xfe1f00
    } else if l >= 8 {
        0xff6309
    } else if l >= 4 {
        0xffc800
    } else if l >= 2 {
        0x1ce400
    } else {
        0xeeeeee
    })
}

/// FACEIT level circle
fn level<'a>(l: u64) -> Element<'a, Msg> {
    let c = faceit_color(l);
    container(text(l.to_string()).font(MONO_B).size(10.5).color(c))
        .center_x(22)
        .center_y(22)
        .style(move |_| container::Style {
            background: Some(Background::Color(fade(c, 0.1))),
            border: Border { color: fade(c, 0.8), width: 1.5, radius: 11.0.into() },
            ..Default::default()
        })
        .into()
}

fn hov<'a>(e: impl Into<Element<'a, Msg>>, id: H, msg: Msg) -> Element<'a, Msg> {
    mouse_area(e).on_press(msg).on_enter(Msg::Hover(id, true)).on_exit(Msg::Hover(id, false)).interaction(mouse::Interaction::Pointer).into()
}

fn cell<'a>(e: impl Into<Element<'a, Msg>>, w: u16) -> Element<'a, Msg> {
    container(e).width(Length::FillPortion(w)).clip(true).into()
}

/// Width share of a Players column
fn col_w(k: &str) -> u16 {
    match k {
        "kda" => 13,
        "xhair" | "strafe" => 12,
        _ => 9,
    }
}

fn side_col(side: &str) -> Color {
    match side {
        "CT" => col(CT),
        "T" => col(T),
        "W" => col(TEAL),
        "L" => col(RED),
        _ => col(DIM),
    }
}

/// Team name; matchmaking has sides instead of names
fn team_name(t: &Value, side: &str) -> String {
    let n = t["name"].as_str().unwrap_or("").trim();
    match n {
        "" | "TERRORIST" | "CT" | "Terrorist" | "Counter-Terrorist" => if side == "CT" { t!("Counter-Terrorists").into() } else { t!("Terrorists").into() },
        n => n.to_string(),
    }
}

fn side_chip<'a>(side: &str) -> Element<'a, Msg> {
    let c = side_col(side);
    container(text(side.to_string()).font(MONO_B).size(10.5).color(c))
        .padding([2, 7])
        .style(move |_| container::Style {
            background: Some(Background::Color(fade(c, 0.12))),
            border: Border { color: fade(c, 0.45), width: 1.0, radius: 6.0.into() },
            ..Default::default()
        })
        .into()
}

fn pill<'a>(s: String) -> Element<'a, Msg> {
    container(text(s).font(MONO).size(11).color(col(TEXT)))
        .padding([3, 10])
        .style(|_| container::Style {
            background: Some(Background::Color(white(0.05))),
            border: Border { color: col(LINE_HI), width: 1.0, radius: 999.0.into() },
            ..Default::default()
        })
        .into()
}

fn clips_badge<'a>(n: usize, on: bool) -> Element<'a, Msg> {
    let sl = if on { 1.0 } else { 0.0 };
    container(text(clipforge_core::i18n::plural(n as u64, "{n} clip", "{n} clips")).font(MONO_B).size(10).wrapping(text::Wrapping::None).color(mix(col(ACC), col(0x0b0a14), sl)))
        .padding([1, 7])
        .style(move |_| container::Style {
            background: Some(Background::Color(mix(ca(ACC, 0.1), col(ACC), sl))),
            border: Border { color: ca(ACC, 0.4), width: 1.0, radius: 999.0.into() },
            ..Default::default()
        })
        .into()
}

/// Dossier header: map color as a stripe on the left and a soft glow
fn hero_box<'a>(e: Element<'a, Msg>, tint: Color) -> Element<'a, Msg> {
    container(e)
        .padding([20, 24])
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Gradient(iced::Gradient::Linear(
                iced::gradient::Linear::new(iced::Radians(std::f32::consts::FRAC_PI_2)).add_stop(0.0, fade(tint, 0.13)).add_stop(0.55, fade(tint, 0.03)).add_stop(1.0, white(0.01)),
            ))),
            border: Border { color: fade(tint, 0.28), width: 1.0, radius: 14.0.into() },
            ..Default::default()
        })
        .into()
}

fn rule<'a>() -> Element<'a, Msg> {
    container(Space::new()).width(Length::Fill).height(1).style(|_| crate::bg(col(LINE))).into()
}

/// Framed table: rows without their own borders, thin lines between them
fn frame<'a>(c: iced::widget::Column<'a, Msg>) -> Element<'a, Msg> {
    container(c)
        .width(Length::Fill)
        .clip(true)
        .style(|_| container::Style {
            background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.18))),
            border: Border { color: col(LINE), width: 1.0, radius: 12.0.into() },
            ..Default::default()
        })
        .into()
}

/// Team strip in a table: side label, name, score and the rest on the right
fn team_bar<'a>(side: &str, name: String, right: Element<'a, Msg>) -> Element<'a, Msg> {
    let c = side_col(side);
    container(row![side_chip(side), text(name).font(UI_M).size(13).color(Color::WHITE), space::horizontal(), right].spacing(10).align_y(iced::Alignment::Center))
        .padding([9, 16])
        .width(Length::Fill)
        .style(move |_| container::Style { background: Some(Background::Color(fade(c, 0.06))), ..Default::default() })
        .into()
}

/// Table row: the selected one gets a purple stripe and a background, the hovered one is lighter
fn table_row<'a>(r: iced::widget::Row<'a, Msg>, on: bool, h: f32) -> Element<'a, Msg> {
    let sl = if on { 1.0 } else { 0.0 };
    let bar = container(Space::new()).width(3).height(Length::Fill).style(move |_| container::Style {
        background: Some(Background::Color(mix(Color::TRANSPARENT, col(ACC), sl))),
        ..Default::default()
    });
    container(row![bar, container(r).padding([10, 13]).width(Length::Fill)].height(Length::Shrink))
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(mix(white(0.035 * h), ca(ACC, 0.09), sl))),
            ..Default::default()
        })
        .into()
}

fn mono<'a>(s: impl text::IntoFragment<'a>, c: Color) -> iced::widget::Text<'a> {
    text(s).font(MONO).size(12.5).color(c)
}

impl App {
    /// After the dossier is parsed: FACEIT levels of the players (with a key, if the dossier doesn't have them)
    pub(crate) fn dz_levels(&mut self) -> Task<Msg> {
        let dev = if std::mem::take(&mut self.dz.dev_card) { Task::done(Msg::Dz(ZMsg::Card)) } else { Task::none() };
        // the FACEIT tab is open: load the match right away, without a click
        let fc = if self.dz.sec == 4 { self.dz_match() } else { Task::none() };
        Task::batch([dev, fc, self.dz_levels_fetch()])
    }

    fn dz_levels_fetch(&mut self) -> Task<Msg> {
        let key = self.settings.faceit_key.trim().to_string();
        let Some(info) = &self.demo_info() else { return Task::none() };
        if key.len() < 32 || info.get("faceit").is_some_and(|f| f.is_object()) {
            return Task::none();
        }
        let ids: Vec<String> = info["players"].as_array().map(|a| a.iter().filter_map(|p| p["id"].as_str().map(str::to_string)).collect()).unwrap_or_default();
        let Some(path) = self.demo.parsed.as_ref().map(|p| p.path.clone()) else { return Task::none() };
        self.dz.levels_err = None;
        Task::perform(blocking(move || clipforge_core::faceit::faceit_levels(key, ids)), move |r| Msg::Dz(ZMsg::Levels(path.clone(), r)))
    }

    pub(crate) fn dz_update(&mut self, m: ZMsg) -> Task<Msg> {
        self.now = Instant::now();
        match m {
            ZMsg::Sec(s) => {
                self.dz.sec = s;
                if s == 4 {
                    // FACEIT didn't answer last time, try again
                    if let Some(id) = self.demo_info().and_then(|i| i["faceitId"].as_str().map(str::to_string)) {
                        if self.dz.matches.get(&id).is_some_and(|r| r.is_err()) {
                            self.dz.matches.remove(&id);
                        }
                    }
                    return self.dz_match();
                }
            }
            ZMsg::View(v) => self.dz.view = v,
            ZMsg::Copy(code) => {
                self.dz.copied = Some((code.clone(), Instant::now()));
                return iced::clipboard::write(code);
            }
            ZMsg::Levels(path, r) => match r {
                Ok(l) => {
                    if self.demo.parsed.as_ref().is_some_and(|p| p.path == path) {
                        let map: serde_json::Map<String, Value> = l.into_iter().map(|(k, (lv, elo))| (k, json!([lv, elo]))).collect();
                        if let Some(i) = self.demo.info_mut() {
                            i["faceit"] = Value::Object(map);
                            demo::save_info(&path, i);
                        }
                    }
                }
                Err(e) => self.dz.levels_err = Some(e),
            },
            ZMsg::Match(id, r) => {
                if self.dz.loading.as_ref() == Some(&id) {
                    self.dz.loading = None;
                }
                self.dz.matches.insert(id, r.map(|b| *b));
            }
            ZMsg::Room(url) => {
                let _ = clipforge_core::faceit::faceit_open(url);
            }
            ZMsg::Retry => {
                if let Some(id) = self.demo_info().and_then(|i| i["faceitId"].as_str().map(str::to_string)) {
                    self.dz.matches.remove(&id);
                }
                return self.dz_match();
            }
            ZMsg::Card => {
                let (Some(info), Some(pid)) = (self.demo_info().cloned(), self.demo_player()) else { return Task::none() };
                self.dz.card_busy = true;
                return Task::perform(
                    blocking(move || card::render(&info, &pid).map(|c| std::sync::Arc::new((c, card::file_name(&info, &pid))))),
                    |r| Msg::Dz(ZMsg::CardReady(r)),
                );
            }
            ZMsg::CardReady(r) => {
                self.dz.card_busy = false;
                match r {
                    Ok(c) => {
                        let h = iced::widget::image::Handle::from_bytes(c.0.png.clone());
                        self.dz.card = Some((c, h));
                        self.dz.card_msg.clear();
                    }
                    Err(e) => self.dz.card_msg = t!("couldn't draw it: {e}", e),
                }
            }
            ZMsg::CardSave => {
                let Some((c, _)) = &self.dz.card else { return Task::none() };
                let c = c.clone();
                let dir = self.settings.paths.out.clone();
                return Task::perform(
                    blocking(move || {
                        let mut d = rfd::FileDialog::new().add_filter("PNG", &["png"]).set_file_name(&c.1);
                        if !dir.is_empty() {
                            d = d.set_directory(&dir);
                        }
                        d.save_file().map(|p| std::fs::write(&p, &c.0.png).map(|_| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()).map_err(|e| e.to_string()))
                    }),
                    |r| Msg::Dz(ZMsg::CardSaved(r)),
                );
            }
            ZMsg::CardSaved(r) => match r {
                Some(Ok(n)) => self.dz.card_msg = t!("saved · {n}", n),
                Some(Err(e)) => self.dz.card_msg = t!("couldn't save: {e}", e),
                None => {}
            },
            ZMsg::CardCopy => {
                if let Some((c, _)) = &self.dz.card {
                    let img = arboard::ImageData { width: c.0.w as usize, height: c.0.h as usize, bytes: std::borrow::Cow::Borrowed(&c.0.rgba) };
                    self.dz.card_msg = match arboard::Clipboard::new().and_then(|mut cb| cb.set_image(img)) {
                        Ok(()) => t!("copied, paste it into Discord with Ctrl+V").into(),
                        Err(e) => t!("couldn't copy: {e}", e),
                    };
                }
            }
            ZMsg::CardClose => {
                self.dz.card = None;
                self.dz.card_msg.clear();
            }
        }
        Task::none()
    }

    fn dz_match(&mut self) -> Task<Msg> {
        let key = self.settings.faceit_key.trim().to_string();
        let Some(id) = self.demo_info().and_then(|i| i["faceitId"].as_str().map(str::to_string)) else { return Task::none() };
        if key.len() < 32 || self.dz.matches.contains_key(&id) || self.dz.loading.as_ref() == Some(&id) {
            return Task::none();
        }
        self.dz.loading = Some(id.clone());
        Task::perform(blocking(move || clipforge_core::faceit::faceit_match(key, id.clone()).map(Box::new).map_err(|e| (id, e))), |r| match r {
            Ok(v) => Msg::Dz(ZMsg::Match(v["id"].as_str().unwrap_or_default().to_string(), Ok(v))),
            Err((id, e)) => Msg::Dz(ZMsg::Match(id, Err(e))),
        })
    }

    // ---------- view ----------

    /// Dossier: a placeholder while the match is parsed, then the header with the score and the tabs
    pub(crate) fn dossier_card(&self) -> Element<'_, Msg> {
        let Some(info) = self.demo_info() else {
            let map = self.demo.parsed.as_ref().and_then(|p| self.arc.list.iter().find(|a| a.path.eq_ignore_ascii_case(&p.path))).map(|a| a.map().to_string()).unwrap_or_default();
            let mut c = column![].spacing(8);
            if !map.is_empty() {
                c = c.push(text(home::map_name(&map)).font(HEAD).size(26).color(Color::WHITE));
            }
            c = c.push(row![text("●").size(10).color(col(ACC)), mono(t!("Going through the match tick by tick..."), col(DIM))].spacing(8).align_y(iced::Alignment::Center));
            return self.card(t!("Match stats"), t!("reading...").into(), hero_box(c.into(), col(home::map_tint(&map))), Length::Fill);
        };
        let map = info["map"].as_str().unwrap_or("");
        let tint = col(home::map_tint(map));

        // header: map on the left, scoreboard on the right
        let mut facts = row![].spacing(6);
        for s in [
            info["source"].as_str().unwrap_or("").to_string(),
            fmt_dur(info["matchSec"].as_u64().unwrap_or(0)),
            t!("{n} rounds", n = info["rounds"].as_u64().unwrap_or(0)),
        ] {
            if !s.is_empty() {
                facts = facts.push(pill(s));
            }
        }
        let left = column![mono(map.to_string(), fade(tint, 0.9)).size(11.5), text(home::map_name(map)).font(HEAD).size(30).color(Color::WHITE), facts, self.match_3d_btn()].spacing(8);
        let mut hero = row![left, space::horizontal()].align_y(iced::Alignment::Center);
        let teams = info["teams"].as_array().cloned().unwrap_or_default();
        if teams.len() == 2 {
            let block = |t: &Value, other: &Value, right: bool| -> Element<'_, Msg> {
                let win = t["score"].as_u64() > other["score"].as_u64();
                let side = t["side"].as_str().unwrap_or("").to_string();
                let sc = side_col(&side);
                let mut name = column![
                    row![side_chip(&side), text(team_name(t, &side)).font(UI_M).size(14).color(if win { Color::WHITE } else { col(TEXT) }).wrapping(text::Wrapping::None)]
                        .spacing(8)
                        .align_y(iced::Alignment::Center)
                ]
                .spacing(5)
                .align_x(if right { iced::Alignment::Start } else { iced::Alignment::End });
                if let Some(avg) = self.team_level(info, &side) {
                    name = name.push(mono(t!("avg FACEIT {avg}", avg = format!("{avg:.1}")), col(DIM)).size(11));
                }
                let score = text(t["score"].as_u64().unwrap_or(0).to_string()).font(HEAD).size(40).color(if win { Color::WHITE } else { fade(sc, 0.55) });
                let r = if right { row![score, name] } else { row![name, score] };
                r.spacing(16).align_y(iced::Alignment::Center).into()
            };
            let board = row![
                block(&teams[0], &teams[1], false),
                text("—").font(HEAD).size(22).color(fade(col(DIM), 0.6)),
                block(&teams[1], &teams[0], true),
            ]
            .spacing(18)
            .align_y(iced::Alignment::Center);
            hero = hero.push(board);
        }

        let has_fc = info["faceitId"].as_str().is_some_and(|s| !s.is_empty());
        let mut tabs = row![].spacing(22).align_y(iced::Alignment::End);
        for (i, l) in SECTIONS.iter().enumerate() {
            if i == 4 && !has_fc {
                continue;
            }
            let on = self.dz.sec as usize == i;
            let id = H::Dz(HV_SEC + i as u32);
            let h = if on { 0.0 } else { self.hv(id) };
            let sl = self.sel(id, on);
            let n = info["chat"].as_array().map_or(0, Vec::len);
            let mut lab = row![text(clipforge_core::i18n::tr(l)).font(UI_M).size(14).color(mix(mix(col(DIM), col(TEXT), h), Color::WHITE, sl))].spacing(6).align_y(iced::Alignment::Center);
            if i == 2 && n > 0 {
                lab = lab.push(mono(n.to_string(), col(DIM)).size(11));
            }
            let bar_c = mix(fade(col(LINE_HI), h), col(ACC), sl);
            let b = column![lab, container(Space::new()).width(Length::Fill).height(2).style(move |_| container::Style {
                background: Some(Background::Color(bar_c)),
                border: Border { radius: 1.0.into(), ..Default::default() },
                ..Default::default()
            })]
            .spacing(9)
            .width(Length::Shrink);
            tabs = tabs.push(hov(b, id, Msg::Dz(ZMsg::Sec(i as u8))));
        }
        tabs = tabs.push(space::horizontal());
        {
            let id = H::Dz(HV_CARD);
            let h = self.hv(id);
            let busy = self.dz.card_busy;
            let b = container(text(if busy { t!("drawing...") } else { t!("✦ Player card") }).font(UI_M).size(12.5).color(mix(col(ACC), Color::WHITE, h)))
                .padding([6, 14])
                .style(move |_| container::Style {
                    background: Some(Background::Color(ca(ACC, 0.08 + 0.08 * h))),
                    border: Border { color: ca(ACC, 0.45 + 0.35 * h), width: 1.0, radius: 999.0.into() },
                    ..Default::default()
                });
            let b = crate::lobby::tip(hov(b, id, Msg::Dz(ZMsg::Card)), t!("A 1080×1920 image with the chosen player's match summary, for stories or Discord").into());
            tabs = tabs.push(container(b).padding(Padding { bottom: 8.0, ..Padding::ZERO }));
        }
        if let Some(e) = &self.dz.levels_err {
            tabs = tabs.push(container(mono(format!("FACEIT: {e}"), col(RED)).size(11)).padding(Padding { bottom: 10.0, ..Padding::ZERO }));
        }
        let tabs = column![tabs, rule()].spacing(0);

        let sec = if self.dz.sec == 4 && !has_fc { 0 } else { self.dz.sec };
        let body: Element<Msg> = match sec {
            1 => self.dz_facts(info),
            2 => self.dz_chat(info),
            3 => self.dz_server(info),
            4 => self.dz_faceit(info),
            _ => self.dz_players(info),
        };
        let c = column![hero_box(hero.into(), tint), tabs, body].spacing(18);
        self.card(t!("Match stats"), t!("click a player to see their moments below").into(), c, Length::Fill)
    }

    /// Player card window over everything: preview, "Save PNG", "Copy"
    pub(crate) fn card_modal(&self) -> Option<Element<'_, Msg>> {
        let (c, img) = self.dz.card.as_ref()?;
        let pic = container(iced::widget::image(img.clone()).width(405).height(720)).style(|_| container::Style {
            border: Border { color: col(LINE_HI), width: 1.0, radius: 12.0.into() },
            ..Default::default()
        });
        let btn = |id: u32, label: &'static str, msg: Msg, main: bool| -> Element<'_, Msg> {
            let id = H::Dz(id);
            let h = self.hv(id);
            let b = container(text(label).font(UI_M).size(13.5).color(if main { col(0x0b0a14) } else { mix(col(TEXT), Color::WHITE, h) }))
                .padding([10, 18])
                .width(Length::Fill)
                .center_x(Length::Fill)
                .style(move |_| container::Style {
                    background: Some(if main { crate::grad(1.0 - 0.1 * h) } else { Background::Color(white(0.04 + 0.04 * h)) }),
                    border: Border { color: if main { Color::TRANSPARENT } else { col(LINE_HI) }, width: 1.0, radius: 10.0.into() },
                    ..Default::default()
                });
            hov(b, id, msg)
        };
        let side = column![
            text(t!("Player card")).font(UI_M).size(18).color(Color::WHITE),
            mono(c.1.clone(), col(DIM)).size(11.5),
            text(t!("1080×1920, for stories, Discord or the team chat.")).size(13).color(col(DIM)),
            Space::new().height(8),
            btn(HV_CARD_COPY, t!("Copy"), Msg::Dz(ZMsg::CardCopy), true),
            btn(HV_CARD_SAVE, t!("Save PNG..."), Msg::Dz(ZMsg::CardSave), false),
            btn(HV_CARD_CLOSE, t!("Close"), Msg::Dz(ZMsg::CardClose), false),
            mono(self.dz.card_msg.clone(), col(TEAL)).size(11.5),
        ]
        .spacing(10)
        .width(250);
        let boxed = container(row![pic, side].spacing(24)).padding(22).style(|_| container::Style {
            background: Some(Background::Color(Color::from_rgb8(0x13, 0x13, 0x18))),
            border: Border { color: col(LINE_HI), width: 1.0, radius: 16.0.into() },
            shadow: crate::sh(iced::Shadow { color: Color::from_rgba(0.0, 0.0, 0.0, 0.6), offset: iced::Vector::new(0.0, 24.0), blur_radius: 60.0 }),
            ..Default::default()
        });
        let mp = self.modal_p(1);
        let back = mouse_area(container(Space::new()).width(Length::Fill).height(Length::Fill).style(move |_| crate::bg(Color::from_rgba(0.01, 0.02, 0.03, 0.72 * mp)))).on_press(Msg::Dz(ZMsg::CardClose));
        let front = container(self.pop(1, iced::widget::opaque(boxed), iced::Vector::new(0.0, 18.0))).width(Length::Fill).height(Length::Fill).center_x(Length::Fill).center_y(Length::Fill).padding(24);
        Some(iced::widget::stack![back, front].into())
    }

    fn team_level(&self, info: &Value, side: &str) -> Option<f64> {
        let fc = info.get("faceit")?;
        let ls: Vec<f64> = info["players"].as_array()?.iter().filter(|p| p["side"] == side).filter_map(|p| fc[p["id"].as_str()?][0].as_f64()).collect();
        (!ls.is_empty()).then(|| ls.iter().sum::<f64>() / ls.len() as f64)
    }

    fn dz_players<'a>(&'a self, info: &'a Value) -> Element<'a, Msg> {
        let me = self.demo_player();
        let counts = self.demo.parsed.as_ref().map(|p| demo::clip_count(&p.clips)).unwrap_or_default();
        let fc = info.get("faceit");
        let players = info["players"].as_array().cloned().unwrap_or_default();
        // best in the column gets the accent
        let best = |k: &str| players.iter().filter_map(|p| p[k].as_f64()).fold(f64::MIN, f64::max);
        let (b_k, b_adr, b_hs, b_acc) = (best("kills"), best("adr"), best("hs"), best("accuracy"));
        let val = |v: &Value, b: f64, s: String| -> Element<'a, Msg> {
            let top = v.as_f64().is_some_and(|x| x == b && x > 0.0);
            text(s).font(if top { MONO_B } else { MONO }).size(12.5).color(if top { col(ACC) } else { col(TEXT) }).wrapping(text::Wrapping::None).into()
        };

        let mut head = row![cell(mono(t!("Player"), col(DIM)).size(11), 24)].spacing(8);
        for (k, l, hint) in COLS {
            let t = mono(clipforge_core::i18n::tr(l).to_uppercase(), col(DIM)).size(10.5);
            let e: Element<Msg> = if hint.is_empty() { t.into() } else { crate::lobby::tip(t, clipforge_core::i18n::tr(hint).to_string()) };
            head = head.push(cell(e, col_w(k)));
        }
        let mut table = column![container(head).padding([10, 16])].spacing(0);
        let teams = info["teams"].as_array().cloned().unwrap_or_default();
        let mut i = 0u32;
        for side in ["CT", "T"] {
            let tm = teams.iter().find(|t| t["side"] == side);
            let mut right = row![].spacing(10).align_y(iced::Alignment::Center);
            if let Some(avg) = self.team_level(info, side) {
                right = right.push(mono(t!("avg FACEIT {avg}", avg = format!("{avg:.1}")), col(DIM)).size(11));
            }
            if let Some(t) = tm {
                right = right.push(text(t["score"].as_u64().unwrap_or(0).to_string()).font(HEAD).size(15).color(side_col(side)));
            }
            table = table.push(team_bar(side, tm.map(|t| team_name(t, side)).unwrap_or_else(|| side.to_string()), right.into()));
            for p in players.iter().filter(|p| p["side"] == side) {
                let pid = p["id"].as_str().unwrap_or("").to_string();
                let on = me.as_deref() == Some(pid.as_str());
                let id = H::Dz(HV_ROW + i);
                let h = if on { 0.0 } else { self.hv(id) };
                let sl = self.sel(id, on);
                let mut name = row![].spacing(9).align_y(iced::Alignment::Center);
                name = name.push(match fc.and_then(|f| f[&pid][0].as_u64()) {
                    Some(l) => level(l),
                    None => container(Space::new()).width(22).into(),
                });
                name = name.push(text(p["name"].as_str().unwrap_or("").to_string()).font(UI_M).size(13.5).color(mix(mix(col(TEXT), Color::WHITE, h), Color::WHITE, sl)).wrapping(text::Wrapping::None));
                if let Some(n) = counts.get(&pid).filter(|n| **n > 0) {
                    name = name.push(clips_badge(*n as usize, on));
                }
                let mut r = row![cell(name, 24)].spacing(8).align_y(iced::Alignment::Center);
                for (k, _, _) in COLS {
                    let e: Element<Msg> = match k {
                        "kda" => row![
                            val(&p["kills"], b_k, num(&p["kills"])),
                            mono(" / ", fade(col(DIM), 0.6)),
                            mono(num(&p["deaths"]), col(TEXT)),
                            mono(" / ", fade(col(DIM), 0.6)),
                            mono(num(&p["assists"]), col(DIM))
                        ]
                        .into(),
                        "adr" => val(&p["adr"], b_adr, num(&p["adr"])),
                        "hs" => val(&p["hs"], b_hs, format!("{}%", num(&p["hs"]))),
                        "accuracy" => if p["accuracy"].is_null() { mono("-", col(DIM)).into() } else { val(&p["accuracy"], b_acc, format!("{}%", num(&p["accuracy"]))) },
                        "strafe" => {
                            let v = p["strafe"].as_f64();
                            let c = match v {
                                Some(v) if v >= 85.0 => col(TEAL),
                                Some(v) if v < 70.0 => col(RED),
                                _ => col(TEXT),
                            };
                            mono(v.map_or("-".into(), |_| format!("{}%", num(&p["strafe"]))), c).into()
                        }
                        "ttk" => mono(if p["ttk"].is_null() { "-".into() } else { t!("{n} ms", n = num(&p["ttk"])) }, col(TEXT)).into(),
                        "open" => row![mono(num(&p["openK"]), col(TEAL)), mono(" / ", fade(col(DIM), 0.6)), mono(num(&p["openD"]), col(RED))].into(),
                        "dist" => mono(t!("{n} km", n = format!("{:.1}", p["dist"].as_f64().unwrap_or(0.0) / 1000.0)), col(TEXT)).into(),
                        "ping" => mono(num(&p["ping"]), col(TEXT)).into(),
                        _ => self.xhair(i, p["crosshair"].as_str().unwrap_or("")),
                    };
                    r = r.push(cell(e, col_w(k)));
                }
                table = table.push(rule());
                table = table.push(hov(table_row(r, on, h), id, Msg::Demo(crate::demo_view::DMsg::Player(pid))));
                i += 1;
            }
        }
        frame(table)
    }

    fn xhair(&self, i: u32, code: &str) -> Element<'_, Msg> {
        if code.is_empty() {
            return mono("-", col(DIM)).into();
        }
        let id = H::Dz(HV_XHAIR + i);
        let h = self.hv(id);
        let copied = self.dz.copied.as_ref().is_some_and(|(c, at)| c == code && at.elapsed().as_secs_f32() < 1.4);
        let fg = if copied { col(TEAL) } else { mix(col(DIM), col(ACC), h) };
        let b = container(text(if copied { t!("✓ copied") } else { t!("copy") }).font(MONO).size(11).color(fg)).padding([3, 9]).style(move |_| container::Style {
            background: Some(Background::Color(if copied { fade(col(TEAL), 0.08) } else { ca(ACC, 0.08 * h) })),
            border: Border { color: if copied { fade(col(TEAL), 0.5) } else { mix(col(LINE_HI), ca(ACC, 0.6), h) }, width: 1.0, radius: 999.0.into() },
            ..Default::default()
        });
        hov(b, id, Msg::Dz(ZMsg::Copy(code.to_string())))
    }

    fn dz_facts<'a>(&'a self, info: &'a Value) -> Element<'a, Msg> {
        let f = &info["facts"];
        // tile height follows the content: equal.rs lines them up per row
        let big = |label: &str, value: String, sub: String, c: Color| -> Element<'a, Msg> {
            container(column![mono(label.to_uppercase(), col(DIM)).size(10.5), text(value).font(HEAD).size(30).color(c), text(sub).size(13).color(col(TEXT))].spacing(8))
                .padding([16, 18])
                .width(Length::Fill)
                .style(move |_| container::Style {
                    background: Some(Background::Gradient(iced::Gradient::Linear(
                        iced::gradient::Linear::new(iced::Radians(std::f32::consts::FRAC_PI_2)).add_stop(0.0, fade(c, 0.1)).add_stop(1.0, white(0.01)),
                    ))),
                    border: Border { color: fade(c, 0.3), width: 1.0, radius: 14.0.into() },
                    ..Default::default()
                })
                .into()
        };
        let mut wide: Vec<Element<Msg>> = Vec::new();
        if let Some(l) = f.get("longest").filter(|l| l.is_object()) {
            wide.push(big(
                t!("longest kill"),
                t!("{n} m", n = l["dist"].as_f64().unwrap_or(0.0).round()),
                t!("{a} → {b} · {w} · round {r}", a = l["name"].as_str().unwrap_or(""), b = l["victim"].as_str().unwrap_or(""), w = weapon(l["weapon"].as_str().unwrap_or("")), r = num(&l["round"])),
                col(ACC),
            ));
        }
        if let Some(o) = f.get("fastestOpen").filter(|o| o.is_object()) {
            wide.push(big(
                t!("fastest opening kill"),
                t!("{n} s", n = format!("{:.1}", o["sec"].as_f64().unwrap_or(0.0))),
                t!("after freeze time · {a} → {b} · {w}", a = o["name"].as_str().unwrap_or(""), b = o["victim"].as_str().unwrap_or(""), w = weapon(o["weapon"].as_str().unwrap_or(""))),
                col(TEAL),
            ));
        }
        let n = |k: &str| num(&f[k]).replace('-', "0");
        let small: Vec<(&str, String)> = vec![
            (t!("headshots"), format!("{} / {}", n("hs"), n("kills"))),
            (t!("shots fired"), n("shots")),
            (t!("wallbang"), n("wallbangs")),
            (t!("kills through smoke"), n("smoke")),
            (t!("jumping"), n("air")),
            (t!("no-scope"), n("noscope")),
            (t!("while blind"), n("blind")),
            (t!("knife kills"), n("knife")),
            (t!("plants / defuses"), format!("{} / {}", n("plants"), n("defuses"))),
            (t!("audible footsteps"), n("footsteps")),
            (t!("team kills"), n("team")),
        ];
        let mut c = column![].spacing(10);
        if !wide.is_empty() {
            c = c.push(crate::equal::equal(wide, 10.0));
        }
        let tiles: Vec<Element<Msg>> = small
            .into_iter()
            .map(|(l, v)| {
                let zero = v == "0" || v == "0 / 0";
                container(column![text(v).font(HEAD).size(20).color(if zero { col(DIM) } else { Color::WHITE }), mono(l, col(DIM)).size(11)].spacing(6))
                    .padding([12, 16])
                    .width(Length::Fill)
                    .style(|_| container::Style {
                        background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.18))),
                        border: Border { color: col(LINE), width: 1.0, radius: 12.0.into() },
                        ..Default::default()
                    })
                    .into()
            })
            .collect();
        c = c.push(crate::demo_view::grid(tiles, 4));
        let me = self.demo_player();
        if let Some(p) = info["players"].as_array().and_then(|a| a.iter().find(|p| p["id"].as_str() == me.as_deref())) {
            let fav = weapon(p["fav"].as_str().unwrap_or(""));
            let stat = |v: String, l: &str| -> Element<'a, Msg> { column![text(v).font(HEAD).size(17).color(Color::WHITE), mono(l.to_string(), col(DIM)).size(10.5)].spacing(4).width(Length::Fill).into() };
            let stats = row![
                stat(if fav.is_empty() { "-".into() } else { fav }, t!("favorite weapon")),
                stat(t!("{n} m", n = num(&p["longest"])), t!("longest kill")),
                stat(t!("{n} s", n = num(&p["flashSec"])), t!("enemies flashed")),
                stat(num(&p["steps"]), t!("footsteps heard")),
                stat(num(&p["wallbangs"]), t!("wallbangs")),
                stat(num(&p["smokeKills"]), t!("kills through smoke")),
            ]
            .spacing(12);
            c = c.push(
                container(column![row![mono(t!("YOU"), col(ACC)).size(10.5), text(p["name"].as_str().unwrap_or("").to_string()).font(UI_M).size(14).color(Color::WHITE)].spacing(10).align_y(iced::Alignment::Center), stats].spacing(12))
                    .padding([16, 18])
                    .width(Length::Fill)
                    .style(|_| container::Style {
                        background: Some(Background::Color(ca(ACC, 0.06))),
                        border: Border { color: ca(ACC, 0.4), width: 1.0, radius: 14.0.into() },
                        ..Default::default()
                    }),
            );
        }
        c.into()
    }

    fn dz_chat<'a>(&'a self, info: &'a Value) -> Element<'a, Msg> {
        let chat = info["chat"].as_array().cloned().unwrap_or_default();
        if chat.is_empty() {
            return text(t!("Nobody used chat in this match.")).size(13.5).color(col(DIM)).into();
        }
        let tr = info["tickrate"].as_f64().unwrap_or(64.0).max(1.0);
        let mut c = column![].spacing(6);
        for m in chat {
            let s = m["tick"].as_f64().unwrap_or(0.0) / tr;
            c = c.push(
                row![
                    container(mono(format!("{}:{:02}", (s / 60.0) as u64, (s % 60.0) as u64), col(DIM))).width(Length::Fixed(52.0)),
                    container(text(m["name"].as_str().unwrap_or("").to_string()).font(UI_M).size(13).color(Color::WHITE).wrapping(text::Wrapping::None)).width(Length::Fixed(160.0)).clip(true),
                    text(m["text"].as_str().unwrap_or("").to_string()).size(13).color(col(TEXT)),
                ]
                .spacing(12),
            );
        }
        c.into()
    }

    fn dz_server<'a>(&'a self, info: &'a Value) -> Element<'a, Msg> {
        let s = |k: &str| match &info[k] {
            Value::String(v) => v.clone(),
            Value::Null => "-".into(),
            v => v.to_string(),
        };
        let mut kv: Vec<(String, String)> = vec![
            (t!("server").into(), s("server")),
            (t!("source").into(), s("source")),
            (t!("game patch").into(), s("patch")),
            (t!("demo format").into(), s("demoVersion")),
            (t!("tickrate").into(), t!("{n} ticks/s", n = s("tickrate"))),
            (t!("length").into(), t!("{n} ticks", n = s("ticks"))),
        ];
        if info["faceitId"].is_string() {
            kv.push((t!("FACEIT match").into(), s("faceitId")));
        }
        for c in info["cvars"].as_array().cloned().unwrap_or_default() {
            if let Some(a) = c.as_array() {
                let v = match a.get(1) {
                    Some(Value::String(v)) => v.clone(),
                    Some(v) => v.to_string(),
                    None => String::new(),
                };
                kv.push((a.first().and_then(Value::as_str).unwrap_or("").to_string(), v));
            }
        }
        let mut c = column![].spacing(5);
        for (k, v) in kv {
            c = c.push(row![container(mono(k, col(DIM))).width(Length::Fixed(240.0)), mono(v, col(TEXT))].spacing(12));
        }
        c.into()
    }

    fn dz_faceit<'a>(&'a self, info: &'a Value) -> Element<'a, Msg> {
        let empty = |s: &str, err: bool| -> Element<'a, Msg> {
            column![text("FACEIT").font(UI_B).size(16).color(col(0xff5500)), text(s.to_string()).size(13.5).color(if err { col(RED) } else { col(DIM) })].spacing(6).into()
        };
        let id = info["faceitId"].as_str().unwrap_or("");
        if self.settings.faceit_key.trim().len() < 32 {
            return empty(t!("Add a FACEIT Data API key in Settings and everything FACEIT knows about this match shows up here."), false);
        }
        let d = match self.dz.matches.get(id) {
            None => return empty(t!("loading the match from FACEIT..."), false),
            Some(Err(e)) => {
                return column![
                    text("FACEIT").font(UI_B).size(16).color(col(0xff5500)),
                    text(e.clone()).size(13.5).color(col(RED)),
                    row![self.chip_btn(H::Dz(HV_RETRY), t!("Retry"), Msg::Dz(ZMsg::Retry))],
                ]
                .spacing(8)
                .into();
            }
            Some(Ok(d)) => d,
        };
        let rounds = d["rounds"].as_f64().unwrap_or(0.0);
        let teams = d["teams"].as_array().cloned().unwrap_or_default();
        let demo_of = |p: &Value| info["players"].as_array().and_then(|a| a.iter().find(|x| x["id"] == p["steamid"])).map(|x| x["adv"].clone()).filter(|a| a.is_object());

        // top strip: competition, region, score, room
        let mut meta: Vec<String> = Vec::new();
        for k in ["competition", "region"] {
            if let Some(s) = d[k].as_str().filter(|s| !s.is_empty()) {
                meta.push(s.to_string());
            }
        }
        if d["bestOf"].as_u64().unwrap_or(1) > 1 {
            meta.push(format!("BO{}", d["bestOf"]));
        }
        meta.push(if d["elo"].as_bool().unwrap_or(false) { t!("ranked").into() } else { t!("unranked").into() });
        let mut strip = row![text("FACEIT").font(UI_B).size(15).color(col(0xff5500)), mono(meta.join(" · "), col(DIM))].spacing(12).align_y(iced::Alignment::Center);
        strip = strip.push(space::horizontal());
        if teams.len() == 2 {
            let s = |t: &Value| text(t["score"].to_string()).font(UI_B).size(18).color(if t["win"].as_bool().unwrap_or(false) { Color::WHITE } else { col(DIM) });
            strip = strip.push(row![s(&teams[0]), text(":").font(UI_B).size(18).color(col(DIM)), s(&teams[1])].spacing(4));
        }
        if let Some(url) = d["url"].as_str().filter(|u| !u.is_empty()) {
            strip = strip.push(self.chip_btn(H::Dz(HV_ROOM), t!("match room ↗"), Msg::Dz(ZMsg::Room(url.to_string()))));
        }

        let mut views = row![].spacing(6);
        for (i, l) in VIEWS.iter().enumerate() {
            let on = self.dz.view as usize == i;
            let id = H::Dz(HV_VIEW + i as u32);
            let h = if on { 0.0 } else { self.hv(id) };
            let sl = self.sel(id, on);
            let b = container(text(clipforge_core::i18n::tr(l)).font(MONO_B).size(11.5).color(mix(mix(col(DIM), col(TEXT), h), col(ACC), sl))).padding([5, 11]).style(move |_| container::Style {
                background: Some(Background::Color(mix(white(0.02 + 0.04 * h), ca(ACC, 0.1), sl))),
                border: Border { color: mix(mix(col(LINE_HI), col(0x44444f), h), ca(ACC, 0.7), sl), width: 1.0, radius: 8.0.into() },
                ..Default::default()
            });
            views = views.push(hov(b, id, Msg::Dz(ZMsg::View(i as u8))));
        }

        // view columns: header and cell (the FACEIT player, who is also in the demo)
        type Cell = Box<dyn Fn(&Value, Option<&Value>) -> (String, Color)>;
        let u = |p: &Value, k: &str| p[k].as_f64().unwrap_or(0.0);
        let pct = |a: f64, b: f64| if b > 0.0 { (a / b * 100.0).round() } else { 0.0 };
        let entry = move |p: &Value, a: Option<&Value>| match a {
            Some(a) => (u(a, "entryK"), u(a, "entryD")),
            None => (u(p, "entryWins"), u(p, "entries") - u(p, "entryWins")),
        };
        let clutch = move |p: &Value, a: Option<&Value>, n: u32| -> Option<(f64, f64)> {
            match a {
                Some(a) => a["clutch"][n.to_string()].as_array().map(|c| (c[0].as_f64().unwrap_or(0.0), c[1].as_f64().unwrap_or(0.0))),
                None if n <= 2 => Some((u(p, &format!("c{n}w")), u(p, &format!("c{n}")) - u(p, &format!("c{n}w")))),
                None => None,
            }
        };
        let nade = |a: Option<&Value>, k: &str| a.map_or(("—".into(), col(DIM)), |a| (num(&a["nades"][k]), col(TEXT)));
        let t = |s: String| (s, col(TEXT));
        let cols: Vec<(&str, Cell)> = match self.dz.view {
            1 => vec![
                (t!("Attempts"), Box::new(move |p, a| { let (k, d) = entry(p, a); t(format!("{} · {}%", k + d, pct(k + d, rounds))) })),
                (t!("Opening kills"), Box::new(move |p, a| t(num(&json!(entry(p, a).0))))),
                (t!("Opening deaths"), Box::new(move |p, a| t(num(&json!(entry(p, a).1))))),
                (t!("Difference"), Box::new(move |p, a| {
                    let (k, d) = entry(p, a);
                    let c = if k > d { col(TEAL) } else if k < d { col(RED) } else { col(TEXT) };
                    (format!("{:+}", (k - d) as i64), c)
                })),
                (t!("Success"), Box::new(move |p, a| { let (k, d) = entry(p, a); if k + d > 0.0 { t(format!("{}%", pct(k, k + d))) } else { ("—".into(), col(DIM)) } })),
                (t!("Trade kills"), Box::new(move |_, a| a.map_or(("—".into(), col(DIM)), |a| t(num(&a["tradeK"]))))),
                (t!("Traded deaths"), Box::new(move |_, a| a.map_or(("—".into(), col(DIM)), |a| t(num(&a["tradedD"]))))),
            ],
            2 => {
                let mut v: Vec<(&str, Cell)> = vec![(
                    t!("Won"),
                    Box::new(move |p, a| {
                        let (w, l) = (1..=5).filter_map(|n| clutch(p, a, n)).fold((0.0, 0.0), |s, c| (s.0 + c.0, s.1 + c.1));
                        if w + l > 0.0 { (format!("{w} / {} · {}%", w + l, pct(w, w + l)), col(TEXT)) } else { ("—".into(), col(DIM)) }
                    }),
                )];
                for (n, l) in [(1, "1v1"), (2, "1v2"), (3, "1v3"), (4, "1v4"), (5, "1v5")] {
                    v.push((l, Box::new(move |p, a| match clutch(p, a, n) {
                        None => ("—".into(), col(DIM)),
                        Some((w, l)) if w + l > 0.0 => (format!("{w}/{}", w + l), if w > 0.0 { col(ACC) } else { col(TEXT) }),
                        Some(_) => ("0".into(), col(DIM)),
                    })));
                }
                v
            }
            3 => vec![
                (t!("Thrown"), Box::new(move |_, a| a.map_or(("—".into(), col(DIM)), |a| t(num(&json!(a["nades"].as_object().map_or(0.0, |o| o.values().filter_map(Value::as_f64).sum::<f64>()))))))),
                ("HE", Box::new(move |_, a| nade(a, "he"))),
                (t!("Flashes"), Box::new(move |_, a| nade(a, "flash"))),
                (t!("Smokes"), Box::new(move |_, a| nade(a, "smoke"))),
                (t!("Molotovs"), Box::new(move |_, a| nade(a, "molly"))),
                (t!("Damage"), Box::new(move |p, _| t(num(&p["utilDmg"])))),
                (t!("Flashed"), Box::new(move |p, a| a.map_or_else(|| t(num(&p["flashed"])), |a| t(format!("{} · {}", num(&a["flashEnemies"]), t!("{n}s", n = num(&a["flashEnemySec"]))))))),
                (t!("Team"), Box::new(move |_, a| a.map_or(("—".into(), col(DIM)), |a| (num(&a["flashTeam"]), if u(a, "flashTeam") > 0.0 { col(RED) } else { col(TEXT) })))),
            ],
            _ => vec![
                (t!("Rating"), Box::new(move |p, _| {
                    let r = u(p, "rating");
                    (format!("{r:.2}"), if r >= 1.8 { col(TEAL) } else if r < 0.85 { col(RED) } else { col(TEXT) })
                })),
                (t!("K/D/A"), Box::new(move |p, _| t(format!("{} / {} / {}", num(&p["kills"]), num(&p["deaths"]), num(&p["assists"]))))),
                ("K/D", Box::new(move |p, _| {
                    let v = u(p, "kills") / u(p, "deaths").max(1.0);
                    (format!("{v:.2}"), if v >= 1.2 { col(TEAL) } else if v < 0.8 { col(RED) } else { col(TEXT) })
                })),
                ("ADR", Box::new(move |p, _| t(format!("{:.0}", u(p, "adr"))))),
                ("HS%", Box::new(move |p, _| t(format!("{}%", num(&p["hsp"]))))),
                ("KAST", Box::new(move |_, a| a.filter(|a| !a["kast"].is_null()).map_or(("—".into(), col(DIM)), |a| t(format!("{}%", num(&a["kast"])))))),
                (t!("Multi"), Box::new(move |p, _| {
                    let l: Vec<String> = [("2K", "k2"), ("3K", "k3"), ("4K", "k4"), ("ACE", "k5")]
                        .iter()
                        .filter(|(_, k)| u(p, k) > 0.0)
                        .map(|(n, k)| if u(p, k) > 1.0 { format!("{n}×{}", u(p, k)) } else { n.to_string() })
                        .collect();
                    if l.is_empty() { ("—".into(), col(DIM)) } else { t(l.join(" ")) }
                })),
            ],
        };

        let me = self.demo_player();
        let mut head = row![cell(mono(t!("Player"), col(DIM)).size(11), 22)].spacing(8);
        for (l, _) in &cols {
            head = head.push(cell(mono(l.to_uppercase(), col(DIM)).size(10.5), 10));
        }
        let mut table = column![container(head).padding([10, 16])].spacing(0);
        for tm in &teams {
            let win = tm["win"].as_bool().unwrap_or(false);
            let right = row![
                mono(t!("halves {a} · {b}{ot}", a = tm["first"], b = tm["second"], ot = if tm["ot"].as_u64().unwrap_or(0) > 0 { format!(" · OT {}", tm["ot"]) } else { String::new() }), col(DIM)).size(11),
                mono(if win { t!("win") } else { t!("loss") }, if win { col(TEAL) } else { col(RED) }).size(11),
                text(tm["score"].to_string()).font(HEAD).size(15).color(if win { Color::WHITE } else { col(DIM) }),
            ]
            .spacing(10)
            .align_y(iced::Alignment::Center);
            table = table.push(team_bar(if win { "W" } else { "L" }, tm["name"].as_str().unwrap_or("").to_string(), right.into()));
            for p in tm["players"].as_array().cloned().unwrap_or_default() {
                let adv = demo_of(&p);
                let mine = p["steamid"].as_str().is_some_and(|s| me.as_deref() == Some(s));
                let mut name = row![].spacing(8).align_y(iced::Alignment::Center);
                if let Some(l) = p["level"].as_u64() {
                    name = name.push(level(l));
                }
                name = name.push(text(p["nick"].as_str().unwrap_or("").to_string()).font(UI_M).size(13.5).color(if mine { Color::WHITE } else { col(TEXT) }).wrapping(text::Wrapping::None));
                let mut r = row![cell(name, 22)].spacing(8).align_y(iced::Alignment::Center);
                for (_, f) in &cols {
                    let (s, c) = f(&p, adv.as_ref());
                    r = r.push(cell(mono(s, c), 10));
                }
                table = table.push(rule());
                table = table.push(table_row(r, mine, 0.0));
            }
        }
        let has_demo = teams.iter().flat_map(|t| t["players"].as_array().cloned().unwrap_or_default()).any(|p| demo_of(&p).is_some());
        let note = if has_demo {
            t!("Entries, trades, clutches and grenades are counted from the demo. The rating is FragLight's, using the HLTV 2.0 formula: FACEIT doesn't publish its own.")
        } else {
            t!("Trades, KAST and grenades by type show up once the demo is parsed. The rating is FragLight's, using the HLTV 2.0 formula.")
        };
        column![strip, views, frame(table), mono(note, col(DIM)).size(11)].spacing(12).into()
    }
}
