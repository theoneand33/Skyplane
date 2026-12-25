//! The list of model providers, in the first-run setup and in the settings.

use super::{Bar, Fields};
use crate::look::{Passage, enabled, kit, line, quiet, secondary, strong, style, white};
use crate::setup::{Agent, AgentKind, AgentStatus, SetupOrder};
use crate::{icons, look};
use cg_core::system::KEYRING;
use rune::{El, TextEdit, Tx, col, el, icon, row, text};
use rune_kit::{Select, SelectAppearance, TextInput};

const ROW: f32 = 48.0;
const NAME: f32 = 122.0;
const ACTION: f32 = 112.0;
/// Four lines. What an agent says about an error can be long, and the list needs room too.
const MOST_MESSAGE: f32 = 64.0;

/// Shown before the user chooses an unofficial agent, and for as long as it is there.
const BAN_RISK: &str = "Unofficial: there is a small chance that your account gets banned for using it.";

pub(super) fn list(bar: &Bar, menus: &mut Vec<El>) -> El {
    let of = |kind| bar.setup.agents.iter().filter(move |agent| agent.kind == kind);
    let mut rows = vec![section("Subscriptions")];
    for agent in of(AgentKind::Subscription) {
        rows.extend([subscription(bar, agent, menus), line()]);
    }
    for agent in of(AgentKind::Unofficial) {
        let risk = quiet(BAN_RISK, 12.0).color(look::WARNING).wrap().pb(8.0);
        rows.extend([subscription(bar, agent, menus), risk, line()]);
    }
    rows.push(custom(bar, of(AgentKind::Custom).next()));
    for agent in of(AgentKind::Local) {
        rows.extend([line(), local(bar, agent, menus)]);
    }
    rows.push(section("API keys").pt(10.0));
    for agent in of(AgentKind::Key) {
        rows.extend([key(bar, agent, menus), line()]);
    }
    rows.pop();
    col().w_full().px(2.0).children(rows)
}

/// A menu that opens from a field. `choose` gets the text of the option.
pub(super) fn select<T: AsRef<str>>(
    bar: &Bar,
    key: String,
    label: &str,
    options: &[T],
    current: Option<&str>,
    choose: impl Fn(&mut Bar, &str) + Clone + 'static,
) -> Select {
    let id = key.clone();
    Select::new(key.clone(), options)
        .label(label)
        .current(current)
        .appearance(SelectAppearance::Field)
        .open(bar.fields.open_select.as_ref() == Some(&key))
        .on_toggle(move |bar: &mut Bar| {
            let open = &mut bar.fields.open_select;
            *open = if open.as_ref() == Some(&id) { None } else { Some(id.clone()) };
        })
        .on_close(|bar: &mut Bar| bar.fields.open_select = None)
        .on_choose(move |bar: &mut Bar, option, _| {
            bar.fields.open_select = None;
            choose(bar, option);
        })
}

fn section(title: &str) -> El {
    text(title.to_owned()).font(style(12.0, 600.0)).color(white(0.6)).py(3.0).role("heading")
}

fn name(title: &str, status: &str, active: bool) -> El {
    let mut heading = row().gap(5.0).items_center().child(strong(title, 13.0).truncate());
    if active {
        heading = heading.child(icon(&icons::CHECK, 12.0).color(white(1.0)));
    }
    col().w(NAME).gap(1.0).child(heading).child(quiet(status, 12.0))
}

fn entry(agent: &Agent, status: &str) -> El {
    row().w_full().h(ROW).gap(12.0).items_center().child(name(&agent.name, status, agent.active))
}

fn button(id: &str, label: &str, spoken: String) -> El {
    secondary(&format!("{id}-action"), label).label(spoken).w(ACTION).px(0.0)
}

fn action(id: &str, label: &str, spoken: String, is_enabled: bool, act: impl Fn(&mut Bar) + 'static) -> El {
    let button = button(id, label, spoken);
    enabled(button, is_enabled, act)
}

fn models(bar: &Bar, agent: &Agent, menus: &mut Vec<El>) -> El {
    let id = agent.id.clone();
    let label = format!("{} model", agent.name);
    let menu = select(
        bar,
        format!("{}-model", agent.id),
        &label,
        &agent.models,
        agent.active.then_some(agent.model.as_str()),
        move |bar, model| bar.set_up(SetupOrder::UseAgent { id: id.clone(), model: model.to_owned() }),
    );
    // Choosing a model is what makes an agent the active one, so the others show theirs as a hint.
    let menu = menu.placeholder(agent.model.clone()).help(agent.model.clone()).fill().build(&kit(), menus);
    el().grow(1.0).min_w(0.0).child(menu)
}

/// Whether another provider is being connected.
fn is_blocked(bar: &Bar, id: &str) -> bool {
    bar.setup.connecting.as_deref().is_some_and(|connecting| connecting != id)
}

fn cancel(agent: &Agent) -> El {
    action(&agent.id, "Cancel", format!("Cancel connecting {}", agent.name), true, |bar| {
        bar.set_up(SetupOrder::CancelConnecting);
    })
}

fn subscription(bar: &Bar, agent: &Agent, menus: &mut Vec<El>) -> El {
    let status = match agent.status {
        AgentStatus::Checking => "Checking",
        AgentStatus::Ready | AgentStatus::FromEnvironment if agent.active => "Active",
        AgentStatus::Ready if agent.kind == AgentKind::Unofficial => "Unofficial",
        AgentStatus::Ready | AgentStatus::FromEnvironment => "Ready",
        AgentStatus::SignedOut => "Signed out",
        AgentStatus::NotInstalled => "Not installed",
        AgentStatus::Unclear => "Check failed",
    };
    let id = agent.id.clone();
    let connect = if bar.setup.connecting.as_ref() == Some(&agent.id) {
        cancel(agent)
    } else {
        let label = if agent.status == AgentStatus::Ready { "Switch account" } else { "Connect" };
        action(&agent.id, label, format!("{label}, {}", agent.name), !is_blocked(bar, &agent.id), move |bar| {
            bar.set_up(SetupOrder::SignIn(id.clone()));
        })
    };
    entry(agent, status).child(models(bar, agent, menus)).child(connect)
}

fn local(bar: &Bar, agent: &Agent, menus: &mut Vec<El>) -> El {
    let status = if agent.active { "Active" } else { "Your server" };
    entry(agent, status).child(models(bar, agent, menus))
}

/// Asks before a key goes away, as only its service can show it again.
fn removal(entry: El, agent: &Agent) -> El {
    let id = agent.id.clone();
    // It is where "Remove" was, so that a double click does not remove the key.
    let keep = secondary(&format!("{id}-keep"), "Keep").label(format!("Keep the {} key", agent.name)).w(ACTION).px(0.0);
    let remove = secondary(&format!("{id}-remove"), "Remove key").label(format!("Remove the {} key", agent.name));
    entry
        .child(quiet("Remove this key?", 12.0).wrap().grow(1.0).min_w(0.0))
        .child(remove.on_press(move |bar: &mut Bar| {
            bar.fields.removing = None;
            bar.set_up(SetupOrder::RemoveKey(id.clone()));
        }))
        .child(keep.on_press(|bar: &mut Bar| bar.fields.removing = None))
}

fn key(bar: &Bar, agent: &Agent, menus: &mut Vec<El>) -> El {
    let status = match agent.status {
        _ if agent.active => "Active",
        AgentStatus::Ready => crate::words::IN_THE_KEYRING,
        AgentStatus::FromEnvironment => "Environment",
        AgentStatus::Checking => "Checking",
        AgentStatus::SignedOut | AgentStatus::NotInstalled | AgentStatus::Unclear => "API key",
    };
    let entry = entry(agent, status);
    let id = agent.id.clone();
    if agent.status == AgentStatus::Ready {
        if bar.fields.removing.as_ref() == Some(&agent.id) {
            return removal(entry, agent);
        }
        let label = format!("Remove the {} key from the {KEYRING}", agent.name);
        let remove = button(&agent.id, "Remove", label).on_press(move |bar: &mut Bar, tx: &mut Tx| {
            bar.fields.removing = Some(id.clone());
            tx.focus_when_shown(format!("{id}-keep"), tx.focus_visible());
        });
        return entry.child(models(bar, agent, menus)).child(remove);
    }
    if agent.status == AgentStatus::FromEnvironment {
        return entry.child(models(bar, agent, menus));
    }
    let empty = TextEdit::default();
    let typed = bar.fields.keys.get(&agent.id).unwrap_or(&empty);
    let can_connect = !typed.text.trim().is_empty() && bar.setup.connecting.is_none();
    let connect = move |bar: &mut Bar| {
        let key = bar.fields.key(&id).text.trim().to_owned();
        if !key.is_empty() && bar.setup.connecting.is_none() {
            bar.set_up(SetupOrder::SaveKey { id: id.clone(), key });
        }
    };
    let (submit, id) = (connect.clone(), agent.id.clone());
    let field = TextInput::new(typed)
        .label(format!("{} API key", agent.name))
        .placeholder("Paste an API key")
        .secure()
        .width(None)
        .on_edit(move |bar: &mut Bar| bar.fields.key(&id))
        .on_submit(move |bar: &mut Bar, _| submit(bar))
        .build(&kit())
        .key(format!("{}-key", agent.id));
    let button = if bar.setup.connecting.as_ref() == Some(&agent.id) {
        cancel(agent)
    } else {
        action(&agent.id, "Connect", format!("Connect {}", agent.name), can_connect, connect)
    };
    entry.child(el().grow(1.0).min_w(0.0).child(field)).child(button)
}

fn custom(bar: &Bar, agent: Option<&Agent>) -> El {
    let active = agent.is_some_and(|agent| agent.active);
    let typed = &bar.fields.custom_agent;
    let connect = |bar: &mut Bar| {
        let command = bar.fields.custom_agent.text.trim().to_owned();
        if !command.is_empty() {
            bar.set_up(SetupOrder::UseCustomAgent(command));
        }
    };
    let field = TextInput::new(typed)
        .label("Command of a custom ACP agent")
        .placeholder("Command of a signed-in ACP agent")
        .width(None)
        .on_edit(|bar: &mut Bar| &mut bar.fields.custom_agent)
        .on_submit(move |bar: &mut Bar, _| connect(bar))
        .build(&kit())
        .key("custom-command");
    row()
        .w_full()
        .h(ROW)
        .gap(12.0)
        .items_center()
        .child(name("Custom ACP", if active { "Active" } else { "Your own agent" }, active))
        .child(el().grow(1.0).min_w(0.0).child(field))
        .child(action("custom", "Use", "Use the custom agent".into(), !typed.text.trim().is_empty(), connect))
}

impl Fields {
    pub(super) fn key(&mut self, id: &str) -> &mut TextEdit {
        self.keys.entry(id.to_owned()).or_default()
    }
}

/// How connecting goes, and a button that checks everything again.
pub(super) fn footer(bar: &Bar) -> El {
    let message = bar.setup.message.clone().unwrap_or_else(|| match bar.setup.active() {
        Some(agent) => format!("Active agent · {}", agent.name),
        None => "No agent is ready yet".into(),
    });
    // The refresh button is beside it.
    let width = bar.page_content() - 40.0;
    let message =
        Passage { key: "message", content: &message, font: style(12.0, 400.0), color: white(0.62), width, most: MOST_MESSAGE };
    row().w_full().gap(10.0).items_center().child(message.view()).child(
        look::round("refresh", &icons::REFRESH, "Check the agents again", None)
            .on_press(|bar: &mut Bar| bar.set_up(SetupOrder::Refresh)),
    )
}
