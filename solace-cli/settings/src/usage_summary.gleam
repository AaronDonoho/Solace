//// The Usage tab: how Solace has been used on this computer, as text a person
//// can read, copy and share.

import gleam/dynamic/decode
import gleam/json
import gleam/list
import gleam/option.{type Option}
import gleam/uri
import lustre/attribute
import lustre/effect.{type Effect}
import lustre/element.{type Element}
import lustre/element/html
import lustre/event
import solace_task

/// How the last copy went, until its moment passes or the text changes.
pub type Copy {
  NotCopied
  Copied
  CopyFailed
}

pub type Model {
  Model(
    /// The period chosen, one of `periods`.
    period: String,
    /// The oldest Solace version included, "" for all.
    since: String,
    /// The Solace versions recorded, newest first.
    versions: List(String),
    /// The summary, "" when there is none to show.
    text: String,
    /// Why there is no summary, "" when there is one.
    notice: String,
    /// The number of the newest request; a reply to an earlier one is dropped.
    asked: Int,
    copy: Copy,
    /// The number of the newest copy; news of an earlier one is dropped.
    copies: Int,
  )
}

pub type Msg {
  ChoosePeriod(String)
  ChooseSince(String)
  /// The reply to the request with this number.
  Loaded(Int, String)
  CopySummary
  /// Whether the clipboard took the copy with this number.
  CopyDone(Int, Bool)
  /// The moment of saying Copied has passed for the copy with this number.
  CopyReset(Int)
}

/// The periods offered: each one's name on the server and its label.
const periods = [
  #("30", "Last 30 days"),
  #("90", "Last 90 days"),
  #("all", "Everything recorded"),
]

/// The tab's styles; the summary can be selected by hand (D-56).
pub const styles =
  ".usage-choices{display:flex;flex-wrap:wrap;gap:0 var(--space-4)}
.usage-text{margin:var(--space-3) 0 0;padding:var(--space-3);border:1px solid var(--line);background:var(--well);color:var(--ink);font-size:13px;white-space:pre-wrap;overflow-wrap:anywhere;user-select:text;-webkit-user-select:text}
"

/// The tab before it has asked for a summary.
pub fn initial() -> Model {
  Model(
    period: "30",
    since: "",
    versions: [],
    text: "",
    notice: "",
    asked: 0,
    copy: NotCopied,
    copies: 0,
  )
}

@external(javascript, "./api.mjs", "request")
fn request(
  path: String,
  method: String,
  body: String,
  receive: fn(String) -> Nil,
) -> Nil

/// Asks for the summary of the period and versions chosen.
pub fn load(model: Model) -> #(Model, Effect(Msg)) {
  let n = model.asked + 1
  let path =
    "/usage-summary?period="
    <> model.period
    <> "&since="
    <> uri.percent_encode(model.since)
  #(
    Model(..model, asked: n),
    effect.from(fn(send) {
      request(path, "GET", "", fn(text) { send(Loaded(n, text)) })
    }),
  )
}

pub fn update(model: Model, msg: Msg) -> #(Model, Effect(Msg)) {
  case msg {
    ChoosePeriod(period) -> load(Model(..model, period:))
    ChooseSince(since) -> load(Model(..model, since:))
    Loaded(n, reply) if n == model.asked -> #(
      loaded(model, reply),
      effect.none(),
    )
    CopySummary -> {
      let n = model.copies + 1
      #(
        Model(..model, copies: n),
        effect.from(fn(send) {
          solace_task.copy_text(model.text, fn(ok) { send(CopyDone(n, ok)) })
        }),
      )
    }
    CopyDone(n, True) if n == model.copies -> #(
      Model(..model, copy: Copied),
      effect.from(fn(send) {
        solace_task.after_copied(fn() { send(CopyReset(n)) })
      }),
    )
    CopyDone(n, False) if n == model.copies -> #(
      Model(..model, copy: CopyFailed),
      effect.none(),
    )
    CopyReset(n) if n == model.copies -> #(
      Model(..model, copy: NotCopied),
      effect.none(),
    )
    Loaded(_, _) | CopyDone(_, _) | CopyReset(_) -> #(model, effect.none())
  }
}

/// The tab after a reply. New text wasn't copied yet, so news of an earlier copy is dropped.
fn loaded(model: Model, reply: String) -> Model {
  let model = Model(..model, copy: NotCopied, copies: model.copies + 1)
  case json.parse(reply, summary_decoder()) {
    Ok(#(text, notice, versions)) ->
      Model(
        ..model,
        text: option.unwrap(text, ""),
        notice: option.unwrap(notice, ""),
        versions:,
      )
    Error(_) ->
      Model(..model, text: "", notice: "The usage summary couldn't be loaded.")
  }
}

fn summary_decoder() -> decode.Decoder(
  #(Option(String), Option(String), List(String)),
) {
  use text <- decode.field("text", decode.optional(decode.string))
  use notice <- decode.field("notice", decode.optional(decode.string))
  use versions <- decode.field("versions", decode.list(decode.string))
  decode.success(#(text, notice, versions))
}

/// The choices, the copy button and the summary, or why there is none.
pub fn view(model: Model) -> Element(Msg) {
  html.section([attribute.attribute("aria-labelledby", "usage")], [
    html.h2([attribute.id("usage")], [html.text("Usage summary")]),
    html.p([], [
      html.text(
        "This is how you have used Solace on this computer. Solace sends nothing itself. To share it, copy it and paste it into an email.",
      ),
    ]),
    case model.versions {
      [] -> element.none()
      versions -> choices(model, versions)
    },
    case model.notice {
      "" -> element.none()
      notice -> html.p([attribute.role("status")], [html.text(notice)])
    },
    case model.text {
      "" -> element.none()
      text ->
        element.fragment([
          copy_button(model.copy),
          html.pre([attribute.class("usage-text")], [html.text(text)]),
        ])
    },
  ])
}

fn choices(model: Model, versions: List(String)) -> Element(Msg) {
  let since =
    list.map(versions, fn(version) { #(version, "Since " <> version) })
  html.div([attribute.class("usage-choices")], [
    choice("Period", "usage-period", periods, model.period, ChoosePeriod),
    choice(
      "Versions",
      "usage-since",
      [#("", "All versions"), ..since],
      model.since,
      ChooseSince,
    ),
  ])
}

fn choice(
  label: String,
  name: String,
  options: List(#(String, String)),
  chosen: String,
  msg: fn(String) -> Msg,
) -> Element(Msg) {
  html.label([attribute.class("field")], [
    html.text(label),
    html.select(
      [attribute.name(name), event.on_change(msg)],
      list.map(options, fn(option) {
        html.option(
          [attribute.value(option.0), attribute.selected(option.0 == chosen)],
          option.1,
        )
      }),
    ),
  ])
}

fn copy_button(copy: Copy) -> Element(Msg) {
  element.fragment([
    html.button([event.on_click(CopySummary)], [
      html.text(case copy {
        Copied -> "Copied"
        NotCopied | CopyFailed -> "Copy summary"
      }),
    ]),
    case copy {
      CopyFailed ->
        html.p([attribute.role("alert")], [
          html.text("Couldn't copy. Select the text and copy it yourself."),
        ])
      NotCopied | Copied -> element.none()
    },
  ])
}
