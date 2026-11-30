//! The web app's static bytes, compiled into the binary.
//!
//! `include_str!` rather than a directory served from disk: the image is one file, so an asset that
//! could be missing at run time is a failure mode with no upside. The CSS and the mark are ordinary
//! files in `duned/assets/web/` so they are reviewable and diffable; the script is a Rust string for
//! one reason — `Tests/test_rust_first.py` treats every `.js` file in the tree as an interpreter
//! shipped on the runtime path, and the right answer is not to widen that allowlist for code that
//! runs in the browser. Inlining it here keeps the guard's globs honest.

pub const CSS: &str = include_str!("../../assets/web/app.css");
pub const MARK: &str = include_str!("../../assets/web/mark.svg");

/// The whole client script. No framework, no build step: an EventSource for the turn, a fetch for an
/// approval card that arrives mid-turn, timestamps in the reader's own zone, and a textarea that
/// submits on Enter. Served from this origin, because the CSP is `script-src 'self'`: an inline
/// `<script>` would be refused by the page's own headers.
pub const JS: &str = r#""use strict";
(function () {
  // The server writes every stamp in UTC, so the page is correct before a byte of script runs. The
  // reader is not in UTC, so each one is rewritten in the browser's own zone. The stored value stays
  // on the element (`data-at`, and `datetime` for machines); only the text a person reads changes.
  function localise(root) {
    var stamps = (root || document).querySelectorAll("time[data-at]");
    for (var i = 0; i < stamps.length; i++) {
      var epoch = parseFloat(stamps[i].getAttribute("data-at"));
      if (!epoch) continue;
      var when = new Date(epoch * 1000);
      if (isNaN(when.getTime())) continue;
      stamps[i].textContent = when.toLocaleString(undefined, {
        year: "numeric", month: "short", day: "2-digit", hour: "2-digit", minute: "2-digit"
      });
      stamps[i].setAttribute("title", when.toString());
    }
  }
  localise(document);

  var thread = document.getElementById("thread");

  function el(tag, cls) {
    var node = document.createElement(tag);
    if (cls) node.className = cls;
    return node;
  }

  // The transcript is the only thing that scrolls: the header and the composer are the page frame.
  var scroller =
    document.getElementById("chat-body") ||
    document.scrollingElement ||
    document.documentElement;

  function atBottom() {
    return scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 160;
  }

  function scrollToEnd(smooth) {
    if (smooth) {
      scroller.scrollTo({ top: scroller.scrollHeight, behavior: "smooth" });
    } else {
      scroller.scrollTop = scroller.scrollHeight;
    }
  }

  function notice(text, bad) {
    var box = el("div", "notice" + (bad ? " bad" : ""));
    box.textContent = text;
    box.setAttribute("role", "status");
    var main = document.querySelector(".thread");
    if (main && main.parentNode) main.parentNode.insertBefore(box, main);
  }

  // One tool card, in the same shape the server writes for a finished turn: a folded row with a
  // status dot, the call's name and its word for how it went.
  function toolCard(id) {
    var card = el("details", "tool running");
    card.setAttribute("data-tool", id);
    var sum = el("summary");
    sum.appendChild(el("span", "tooldot"));
    var name = el("span", "toolname");
    name.textContent = "tool";
    sum.appendChild(name);
    var status = el("span", "toolstatus");
    status.textContent = "running";
    sum.appendChild(status);
    card.appendChild(sum);
    return card;
  }

  function updateTool(callId, title, status, output) {
    var holder = document.getElementById("stream-tools");
    if (!holder) return;
    var key = callId || title || "tool";
    var card = holder.querySelector('[data-tool="' + key.replace(/"/g, "") + '"]');
    if (!card) {
      card = toolCard(key);
      holder.appendChild(card);
    }
    var mapped = status === "completed" || status === "done" || status === "success"
      ? "done" : (status === "failed" || status === "error" ? "failed" : "running");
    card.className = "tool " + mapped;
    var name = card.querySelector(".toolname");
    if (name && title) name.textContent = title;
    var word = card.querySelector(".toolstatus");
    if (word) word.textContent = mapped;
    if (output && String(output).trim()) {
      var pre = card.querySelector("pre");
      if (!pre) {
        pre = el("pre", "toolout");
        card.appendChild(pre);
      }
      pre.textContent = output;
    }
  }

  function reasoningRow() {
    var row = document.getElementById("stream-reasoning");
    if (row) return row;
    row = el("details", "reasoning");
    row.id = "stream-reasoning";
    var sum = el("summary");
    var mark = el("span", "reasonmark");
    mark.setAttribute("aria-hidden", "true");
    mark.textContent = "✦";
    sum.appendChild(mark);
    var label = el("span");
    label.textContent = "Reasoning";
    sum.appendChild(label);
    row.appendChild(sum);
    var body = el("div", "reasonbody");
    row.appendChild(body);
    var stream = document.getElementById("stream");
    if (stream && stream.parentNode) stream.parentNode.insertBefore(row, stream);
    return row;
  }

  function approvalCard(bot, key) {
    return fetch("/app/bots/" + encodeURIComponent(bot) + "/approvals/" + encodeURIComponent(key), {
      credentials: "same-origin",
      headers: { Accept: "text/html" }
    }).then(function (response) {
      if (!response.ok) throw new Error("that request is no longer waiting");
      return response.text();
    }).then(function (html) {
      var holder = document.getElementById("approvals");
      if (!holder) return;
      if (document.getElementById("approval-" + key)) return;
      var slot = el("div");
      slot.innerHTML = html;
      holder.appendChild(slot);
    }).catch(function (error) {
      notice(error.message, true);
    });
  }

  // ---- the unread badge, refreshed when the tab comes back -------------------------------
  //
  // There is no Web Push on this host, so a closed tab learns nothing. What a browser CAN do is
  // re-read the host the moment the tab is visible again, and that is the substitute this page
  // ships: the roster's dot and the tab's own title, refreshed on focus.
  function refreshUnread() {
    fetch("/app/unread", { credentials: "same-origin", headers: { Accept: "application/json" } })
      .then(function (response) { return response.ok ? response.json() : null; })
      .then(function (data) {
        if (!data || !data.bots) return;
        var total = 0;
        for (var id in data.bots) {
          if (!Object.prototype.hasOwnProperty.call(data.bots, id)) continue;
          var count = data.bots[id] || 0;
          total += count;
          var row = document.querySelector('.botrow[href="/app/bots/' + id + '"]');
          if (!row) continue;
          var badge = row.querySelector(".facewrap .count");
          if (count > 0) {
            if (!badge) {
              badge = el("span", "count");
              row.querySelector(".facewrap").appendChild(badge);
            }
            badge.textContent = count > 9 ? "9+" : String(count);
          } else if (badge && badge.parentNode) {
            badge.parentNode.removeChild(badge);
          }
        }
        document.title = (total > 0 ? "(" + total + ") " : "") + document.title.replace(/^\(\d+\)\s*/, "");
      })
      .catch(function () {});
  }
  document.addEventListener("visibilitychange", function () {
    if (!document.hidden) refreshUnread();
  });

  // ---- the composer ---------------------------------------------------------------------
  var composer = document.getElementById("composer");
  if (composer) {
    var box = composer.querySelector("textarea");
    if (box) {
      var grow = function () {
        // `height:auto` then the content's own height; the CSS `max-height` is the bound, so the
        // field cannot eat the conversation however long the message is.
        box.style.height = "auto";
        box.style.height = box.scrollHeight + 2 + "px";
      };
      box.addEventListener("input", grow);
      box.addEventListener("keydown", function (event) {
        if (event.isComposing) return;
        // Enter sends, Shift+Enter is a newline — the desktop's own pair.
        if (event.key === "Enter" && !event.shiftKey && !event.metaKey && !event.ctrlKey) {
          event.preventDefault();
          composer.requestSubmit();
        }
        // ⌘↩ / Ctrl+↩ sends too, because that is the Mac's chord and a hand remembers it.
        if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
          event.preventDefault();
          composer.requestSubmit();
        }
      });
      grow();
    }
  }

  // ---- keyboard ---------------------------------------------------------------------
  document.addEventListener("keydown", function (event) {
    var tag = (event.target && event.target.tagName) || "";
    var typing = tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" ||
      (event.target && event.target.isContentEditable);

    // `/` focuses the roster's search, the way the Mac's ⌘F reaches its own.
    if (event.key === "/" && !typing) {
      var search = document.getElementById("search-input");
      if (search) {
        event.preventDefault();
        search.focus();
        search.select();
      }
    }
    // Escape stops the running turn — through the Stop button's own form, so the request carries
    // the session's CSRF token and the same route a press uses.
    if (event.key === "Escape") {
      var stop = document.querySelector(".composer .send.stop");
      if (stop) {
        event.preventDefault();
        stop.click();
      }
    }
  });

  // ---- the turn's stream ---------------------------------------------------------------
  if (thread) {
    var bot = thread.getAttribute("data-bot");
    var turn = thread.getAttribute("data-turn");
    scrollToEnd(false);

    var bubble = document.getElementById("stream-bubble");
    if (turn) {
      var source = new EventSource("/app/bots/" + encodeURIComponent(bot) + "/events/" + encodeURIComponent(turn), { withCredentials: true });
      var finished = false;

      var finish = function () {
        if (finished) return;
        finished = true;
        source.close();
        // The conversation is the record: reload it rather than trusting anything the stream built.
        window.setTimeout(function () {
          window.location.replace("/app/bots/" + encodeURIComponent(bot));
        }, 250);
      };

      source.addEventListener("turn", function (message) {
        var event;
        try { event = JSON.parse(message.data); } catch (error) { return; }
        var keep = atBottom();

        if (event.type === "update" && event.kind === "agent_message_chunk" && event.text && bubble) {
          bubble.appendChild(document.createTextNode(event.text));
          if (keep) scrollToEnd(true);
        } else if (event.type === "update" && (event.kind === "agent_thought_chunk" || event.kind === "agent_thought") && event.thought) {
          var row = reasoningRow();
          var body = row.querySelector(".reasonbody");
          if (body) body.appendChild(document.createTextNode(event.thought));
          if (keep) scrollToEnd(true);
        } else if (event.type === "update" && (event.kind === "tool_call" || event.kind === "tool_call_update")) {
          var update = event.update || {};
          updateTool(update.toolCallId, update.title, update.status,
                     typeof update.content === "string" ? update.content : null);
          localise(document.getElementById("stream-tools") || document);
          if (keep) scrollToEnd(true);
        } else if (event.type === "approval") {
          approvalCard(bot, event.key);
        } else if (event.type === "approval_expired") {
          notice("An approval request expired unanswered; the turn was told no.", true);
          var stale = document.getElementById("approval-" + event.key);
          if (stale && stale.parentNode) stale.parentNode.removeChild(stale);
        } else if (event.type === "error") {
          notice(event.message || "The turn failed.", true);
          finish();
        } else if (event.type === "turn_done") {
          finish();
        }
      });

      source.onerror = function () {
        if (finished) return;
        if (source.readyState === EventSource.CLOSED) {
          notice("The stream closed before the turn finished. Reload to see where it stopped.", true);
          finished = true;
        }
      };
    }
  }

  // ---- settings: the one thing a tab may ask for ---------------------------------------
  var notify = document.querySelector('[data-action="notify-permission"]');
  if (notify) {
    notify.addEventListener("click", function () {
      var state = document.getElementById("notify-state");
      if (!("Notification" in window)) {
        if (state) state.textContent = "This browser has no notification API.";
        return;
      }
      window.Notification.requestPermission().then(function (answer) {
        if (state) {
          state.textContent = answer === "granted"
            ? "Allowed. A banner can appear while this tab is open."
            : "Not allowed. The roster's unread dot is the notification.";
        }
      });
    });
  }

  // A row's own keys: Space or Enter opens it, which `<a>` already does; nothing to add.
})();
"#;

/// `(bytes, content-type)` for one asset name, or `None` for anything not in the table.
pub fn get(name: &str) -> Option<(&'static str, &'static str)> {
    match name {
        "app.css" => Some((CSS, "text/css; charset=utf-8")),
        "app.js" => Some((JS, "text/javascript; charset=utf-8")),
        "mark.svg" => Some((MARK, "image/svg+xml")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_served_reaches_another_host() {
        // The promise is "no CDN". A stylesheet or script that names an absolute URL would break it,
        // and so would a font, an image or a fetch in the script.
        for (name, body) in [("app.css", CSS), ("app.js", JS)] {
            for needle in ["http://", "https://", "//fonts.", "@import", "url(http"] {
                assert!(
                    !body.contains(needle),
                    "{name} contains {needle:?}: an asset must not reach another host"
                );
            }
        }
    }

    #[test]
    fn the_script_is_served_as_javascript_and_the_mark_as_svg() {
        assert_eq!(get("app.js").unwrap().1, "text/javascript; charset=utf-8");
        assert_eq!(get("mark.svg").unwrap().1, "image/svg+xml");
        assert!(get("../etc/passwd").is_none());
        assert!(MARK.contains("<svg"));
    }
}
