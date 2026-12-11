//// The first-run checklist: what this computer still needs, in plain words.

import gleam/dynamic/decode
import gleam/json
import gleam/list
import gleam/string
import lustre/attribute
import lustre/element.{type Element}
import lustre/element/html
import lustre/event

pub type Item {
  Item(
    id: String,
    label: String,
    ok: Bool,
    why: String,
    steps: List(Step),
    /// Solace installs this tool itself, so the item offers **Install** (D-264).
    install: Bool,
    /// **Install** was pressed and hasn't answered yet.
    installing: Bool,
    /// Why the last install of this tool failed; "" when none did.
    error: String,
    /// What a user should know about a tool that passes, such as the Erlang
    /// build in use; "" when nothing.
    notice: String,
  )
}

/// The tools in a `GET /setup` reply that are missing or carry a notice, or
/// nothing when the reply is not one.
pub fn decode(text: String) -> Result(List(Item), Nil) {
  case json.parse(text, decode.at(["items"], decode.list(item_decoder()))) {
    Ok(items) ->
      Ok(list.filter(items, fn(item) { !item.ok || item.notice != "" }))
    Error(_) -> Error(Nil)
  }
}

fn item_decoder() -> decode.Decoder(Item) {
  use id <- decode.field("id", decode.string)
  use label <- decode.field("label", decode.string)
  use ok <- decode.field("ok", decode.bool)
  use why <- decode.field("why", decode.string)
  use steps <- decode.field("steps", decode.list(step_decoder()))
  use install <- decode.optional_field("install", False, decode.bool)
  use notice <- decode.optional_field("notice", "", decode.string)
  decode.success(Item(id, label, ok, why, steps, install, False, "", notice))
}

/// The checklist, or nothing when no tool is listed. A tool Solace installs
/// itself has an **Install** button, which `install` hears with its id.
/// Gleam and Erlang are marked Required: nothing is checked, tested or built
/// without them (D-264).
pub fn view(
  items: List(Item),
  again: msg,
  install: fn(String) -> msg,
) -> Element(msg) {
  case items {
    [] ->
      html.div(
        [attribute.class("setup"), attribute.attribute("hidden", "")],
        [],
      )
    _ ->
      html.section(
        [
          attribute.class("setup"),
          attribute.attribute("aria-label", "Setup"),
        ],
        [
          html.div([attribute.class("setup-head")], [
            html.h2([], [html.text("Setup")]),
            html.button(
              [attribute.class("setup-again"), event.on_click(again)],
              [html.text("Check again")],
            ),
          ]),
          html.p([], [
            html.text(
              "Solace needs the tools marked Required to check, test and build your projects; the others make part of Solace work. Install any that are missing.",
            ),
          ]),
          html.ul(
            [],
            list.map(items, fn(item) {
              html.li([], [
                html.strong([], [html.text(item.label)]),
                required_marker(item),
                html.text(case item.ok {
                  True -> ": " <> item.notice
                  False -> ". " <> item.why
                }),
                html.div(
                  [attribute.class("setup-steps")],
                  list.map(item.steps, fn(step) {
                    case step.command {
                      True ->
                        html.div([attribute.class("setup-step")], [
                          html.code([], [html.text(step.text)]),
                        ])
                      False ->
                        html.div([attribute.class("setup-step")], [
                          html.text(step.text),
                        ])
                    }
                  }),
                ),
                install_button(item, install),
                install_error(item),
              ])
            }),
          ),
        ],
      )
  }
}

pub type Step {
  Step(text: String, command: Bool)
}

fn step_decoder() -> decode.Decoder(Step) {
  use text <- decode.field("text", decode.string)
  use command <- decode.field("command", decode.bool)
  decode.success(Step(text, command))
}

fn install_button(item: Item, install: fn(String) -> msg) -> Element(msg) {
  case item.install {
    False -> element.none()
    True ->
      html.div([attribute.class("setup-step")], [
        html.button(
          [
            attribute.disabled(item.installing),
            event.on_click(install(item.id)),
          ],
          [
            html.text(case item.installing {
              True -> "Installing…"
              False -> "Install"
            }),
          ],
        ),
      ])
  }
}

/// The checklist once **Install** is pressed for tool `id`.
pub fn installing(items: List(Item), id: String) -> List(Item) {
  list.map(items, fn(item) {
    case item.id == id {
      True -> Item(..item, installing: True, error: "")
      False -> item
    }
  })
}

/// The checklist once tool `id`'s install answered `reply`: the fresh
/// checklist it sends, or the item again with the reason it failed. Another
/// tool still installing stays busy.
pub fn installed(items: List(Item), id: String, reply: String) -> List(Item) {
  case decode(reply) {
    Ok(fresh) -> reloaded(list.filter(items, fn(item) { item.id != id }), fresh)
    Error(_) ->
      list.map(items, fn(item) {
        case item.id == id {
          True ->
            Item(..item, installing: False)
            |> with_install_error(install_failure(item, reply))
          False -> item
        }
      })
  }
}

/// Why tool `item` didn't install, from the refusal's `message`: an unknown
/// route means this version of Solace sent the request where nothing answers it,
/// and a reply with no message means Solace didn't answer at all.
fn install_failure(item: Item, reply: String) -> String {
  case json.parse(reply, decode.at(["message"], decode.string)) {
    Ok(message) ->
      case string.contains(message, "unknown route") {
        True ->
          "Solace couldn't install "
          <> item.label
          <> ": this version has a bug in its install request"
        False -> message
      }
    Error(_) ->
      "Couldn't install " <> item.label <> ": Solace didn't answer. Try again."
  }
}

/// The fresh checklist `fresh` in place of `items`: a tool still installing
/// in `items` stays busy until its own install answers, and a tool still
/// missing keeps why its last install failed.
pub fn reloaded(items: List(Item), fresh: List(Item)) -> List(Item) {
  list.map(fresh, fn(item) {
    case list.find(items, fn(old) { old.id == item.id }) {
      Ok(old) ->
        Item(..item, installing: old.installing)
        |> with_install_error(old.error)
      Error(_) -> item
    }
  })
}

fn required_marker(item: Item) -> Element(msg) {
  case
    !item.ok && { item.install || item.id == "gleam" || item.id == "erlang" }
  {
    True ->
      html.span([attribute.class("setup-required")], [html.text("Required")])
    False -> element.none()
  }
}

fn install_error(item: Item) -> Element(msg) {
  case item.error {
    "" -> element.none()
    error ->
      html.div(
        [attribute.class("setup-error"), attribute.attribute("role", "alert")],
        [html.text(error)],
      )
  }
}

/// `item` with why its install failed; a tool that works shows no install error.
fn with_install_error(item: Item, error: String) -> Item {
  case item.ok {
    True -> item
    False -> Item(..item, error:)
  }
}
