//// The plan usage meters at the right end of the menu: how much of its plan's
//// limits each signed-in agent program has used, as the server lists them.

import gleam/dynamic/decode
import gleam/float
import gleam/int
import gleam/json
import gleam/list
import gleam/option.{type Option, None, Some}
import gleam/result
import lustre
import lustre/attribute
import lustre/component
import lustre/effect.{type Effect}
import lustre/element.{type Element}
import lustre/element/html

/// An agent program and the plan limits it reports.
pub type Program {
  Program(agent: String, label: String, limits: List(Limit))
}

/// The `percent` used, from 0 to 100, and when the limit `resets`, in seconds
/// since the epoch; either is None when unknown.
pub type Limit {
  Limit(name: String, percent: Option(Float), resets: Option(Int))
}

/// `asked` counts the requests sent, and `answered` is the latest one whose
/// list is shown, so an older reply arriving late never replaces a newer one.
pub type Model {
  Model(programs: List(Program), now: Int, asked: Int, answered: Int)
}

pub type Msg {
  /// Time to ask the server again.
  Refresh
  /// The reply to `GET /plan-usage`, and which request it answers.
  Loaded(asked: Int, reply: String)
  /// The time now, in seconds since the epoch.
  Ticked(now: Int)
}

pub fn register() -> Result(Nil, lustre.Error) {
  lustre.register(
    lustre.component(init, update, view, [component.adopt_styles(False)]),
    "solace-plan-usage",
  )
}

pub fn init(_flags: Nil) -> #(Model, Effect(Msg)) {
  let #(model, load) = update(Model([], now(), 0, 0), Refresh)
  #(
    model,
    effect.batch([
      load,
      effect.from(fn(send) { every(30_000, fn() { send(Refresh) }) }),
      effect.from(fn(send) { every(1000, fn() { send(Ticked(now())) }) }),
    ]),
  )
}

pub fn update(model: Model, msg: Msg) -> #(Model, Effect(Msg)) {
  case msg {
    Refresh -> {
      let asked = model.asked + 1
      #(
        Model(..model, asked: asked),
        effect.from(fn(send) {
          load_plan_usage(fn(reply) { send(Loaded(asked, reply)) })
        }),
      )
    }
    Loaded(asked, reply) ->
      case asked > model.answered, decode(reply) {
        True, Ok(programs) -> #(
          Model(..model, programs: programs, answered: asked),
          effect.none(),
        )
        _, _ -> #(model, effect.none())
      }
    Ticked(now) -> #(Model(..model, now: now), effect.none())
  }
}

/// The programs a `GET /plan-usage` reply lists, or nothing when it is not a list.
fn decode(reply: String) -> Result(List(Program), json.DecodeError) {
  json.parse(reply, decode.list(program_decoder()))
}

fn program_decoder() -> decode.Decoder(Program) {
  use agent <- decode.field("agent", decode.string)
  use label <- decode.field("label", decode.string)
  use limits <- decode.field("limits", decode.list(limit_decoder()))
  decode.success(Program(agent, label, limits))
}

fn limit_decoder() -> decode.Decoder(Limit) {
  use name <- decode.field("name", decode.string)
  use percent <- decode.field("percent", decode.optional(decode.float))
  use resets <- decode.field("resets", decode.optional(decode.int))
  decode.success(Limit(name, percent, resets))
}

pub fn view(model: Model) -> Element(Msg) {
  case model.programs {
    [] -> element.none()
    programs ->
      html.div([attribute.class("programs")], [
        html.style([], styles),
        ..list.map(programs, program_view(_, model.now))
      ])
  }
}

fn program_view(program: Program, now: Int) -> Element(msg) {
  let limits = list.map(program.limits, current(_, now))
  let details = "limits-" <> program.agent
  html.div(
    [
      attribute.class("program"),
      attribute.tabindex(0),
      attribute.role("group"),
      attribute.aria_label(program.label),
      attribute.aria_describedby(details),
    ],
    [
      html.div([attribute.class("name")], [html.text(program.label)]),
      case used(limits, "5-hour") {
        Some(percent) -> bar(percent)
        None -> html.div([], [html.text(percent_text(None))])
      },
      case used(limits, "7-day") {
        Some(percent) if percent >=. nearly_used_up -> bar(percent)
        _ -> element.none()
      },
      case limits {
        [] -> element.none()
        _ ->
          html.ul(
            [attribute.id(details), attribute.class("limits")],
            list.map(limits, fn(limit) {
              html.li([], [html.text(limit_text(limit, now))])
            }),
          )
      },
    ],
  )
}

/// The limit as it stands at `now`: once its reset has passed, its percentage
/// and reset are unknown until the server gives a new reading.
fn current(limit: Limit, now: Int) -> Limit {
  case limit.resets {
    Some(resets) if resets <= now -> Limit(limit.name, None, None)
    _ -> limit
  }
}

fn level(percent: Float) -> String {
  case percent {
    _ if percent >=. nearly_used_up -> "high"
    _ if percent >=. 50.0 -> "medium"
    _ -> "low"
  }
}

fn limit_text(limit: Limit, now: Int) -> String {
  let used = limit.name <> " " <> percent_text(limit.percent)
  case limit.resets {
    Some(resets) -> used <> ", resets in " <> countdown(resets - now)
    None -> used
  }
}

/// Rounded down, so the number never reads as a higher color level than the bar.
fn percent_text(percent: Option(Float)) -> String {
  case percent {
    Some(percent) -> int.to_string(float.truncate(percent)) <> "%"
    None -> "not reported"
  }
}

/// The time left in its two largest units: `4d3h`, `2h15m` or `45m`.
fn countdown(seconds: Int) -> String {
  let minutes = seconds / 60
  let hours = minutes / 60
  let days = hours / 24
  case days, hours, minutes {
    0, 0, 0 -> "<1m"
    0, 0, _ -> int.to_string(minutes) <> "m"
    0, _, _ -> int.to_string(hours) <> "h" <> int.to_string(minutes % 60) <> "m"
    _, _, _ -> int.to_string(days) <> "d" <> int.to_string(hours % 24) <> "h"
  }
}

/// The meters give way before the menu's tabs do: a narrow window shortens the
/// program names. The details open below the menu, inside the window's right edge.
const styles =
  ":host{display:block;flex:0 1000 auto;min-width:0;margin-left:auto}
.programs{display:flex;gap:12px}
.program{position:relative;display:flex;flex-direction:column;justify-content:center;gap:4px;box-sizing:border-box;min-width:80px;height:55px;font-size:13px;line-height:1.3;font-variant-numeric:tabular-nums;white-space:nowrap}
.program:focus-visible{outline:2px solid var(--focus);outline-offset:-2px}
.name{overflow:hidden;text-overflow:ellipsis}
.bar{box-sizing:border-box;width:80px;height:8px;border:1px solid var(--soft);background:var(--code);forced-color-adjust:none}
.fill{box-sizing:border-box;height:100%;border-right:1px solid var(--ink)}
.low{background:#2fa35a}.medium{background:#f5c518}.high{background:#e0434b}
.limits{display:none;position:absolute;top:100%;right:0;margin:0;padding:8px 12px;list-style:none;border:1px solid var(--edge);background:var(--paper);color:var(--ink);box-shadow:0 4px 14px #00000033}
.program:hover .limits,.program:focus .limits{display:block}
"

@external(javascript, "./plan_usage_ffi.mjs", "load_plan_usage")
fn load_plan_usage(receive: fn(String) -> Nil) -> Nil

@external(javascript, "./plan_usage_ffi.mjs", "every")
fn every(ms: Int, callback: fn() -> Nil) -> Nil

@external(javascript, "./plan_usage_ffi.mjs", "now")
fn now() -> Int

/// The percentage from which a limit's bar is red, and the 7-day limit has one.
const nearly_used_up = 80.0

/// The percentage used of the limit with this name, when it is known.
fn used(limits: List(Limit), name: String) -> Option(Float) {
  list.find(limits, fn(limit) { limit.name == name })
  |> result.map(fn(limit) { limit.percent })
  |> result.unwrap(None)
}

fn bar(percent: Float) -> Element(msg) {
  let width = int.clamp(float.truncate(percent), min: 0, max: 100)
  html.div([attribute.class("bar")], [
    html.div(
      [
        attribute.class("fill " <> level(percent)),
        attribute.style("width", int.to_string(width) <> "%"),
      ],
      [],
    ),
  ])
}
