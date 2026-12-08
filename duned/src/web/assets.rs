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

/// The block renderer: every type in `docs/BLOCKS.md`, drawn with CSS and SVG.
///
/// An ordinary file rather than a Rust string, unlike [`JS`], because it is the largest script the
/// product serves and it is read by whoever adds a block type — reviewing it here is the point. It
/// is *also* the one interpreter file inside `duned/`, so `docs/RUST-FIRST.md` carries its row:
/// nothing on the host executes it; the reader's browser does.
pub const BLOCKS_JS: &str = include_str!("../../assets/web/blocks.js");

/// The same mark with its eyes blinking, for the sign-in card — the web app's first paint. A second
/// file rather than a script or a replacement: an SVG loaded through `<img>` cannot be animated from
/// the page, and the favicon and the rail must keep the still one.
pub const MARK_BLINK: &str = include_str!("../../assets/web/mark-blink.svg");

/// The whole client script. No framework, no build step: an EventSource for the turn, a fetch for an
/// approval card that arrives mid-turn, timestamps in the reader's own zone, and a textarea that
/// submits on Enter. Served from this origin, because the CSP is `script-src 'self'`: an inline
/// `<script>` would be refused by the page's own headers.
pub const JS: &str = r#"// The phone's drawer: the rail is off-canvas there, so a press opens it and picking a bot closes it.
// The desktop keeps its own fold — that is a form post and a cookie, and this must not interfere.
(function () {
  var shell = document.querySelector(".shell");
  if (!shell) return;
  var button = document.querySelector(".drawer-btn");
  function setDrawer(open) {
    shell.setAttribute("data-drawer", open ? "open" : "closed");
    if (button) button.setAttribute("aria-expanded", open ? "true" : "false");
  }
  if (button) {
    button.addEventListener("click", function (event) {
      // Its own press must not reach the listener below, which closes the drawer on a press outside
      // it: without this the button opened it and the same event closed it again.
      event.stopPropagation();
      setDrawer(shell.getAttribute("data-drawer") !== "open");
    });
  }
  document.addEventListener("click", function (event) {
    if (shell.getAttribute("data-drawer") !== "open") return;
    var rail = document.querySelector(".rail");
    // A press inside the rail on something that goes somewhere closes it; a press outside closes it.
    var inside = rail && rail.contains(event.target);
    var isButton = event.target.closest && event.target.closest("a, button");
    if (!inside || isButton) setDrawer(false);
  });
  document.addEventListener("keydown", function (event) {
    if (event.key === "Escape") setDrawer(false);
  });
})();
// The composer's `+` is a label over a hidden file input. Choosing a file is the whole intent, so the
// upload form is submitted at once; the server answers with the page the form came from.
document.addEventListener("change", function (event) {
  var input = event.target;
  if (!input || input.id !== "attach-input" || !input.files || !input.files.length) return;
  var form = document.getElementById("attach-form");
  if (form) form.submit();
});
"use strict";
(function () {
  // The server writes every stamp in UTC, so the page is correct before a byte of script runs. The
  // reader is not in UTC, so each one is rewritten in the browser's own zone. The stored value stays
  // on the element (`data-at`, and `datetime` for machines); only the text a person reads changes.
  var stamps = document.querySelectorAll("time[data-at]:not([data-rel])");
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

  // A roster row's stamp is a clock reading, not a receipt: `09:25` today, `Yesterday`, the weekday
  // inside the last six days, else `7 Nov`. The same shape `RelativeTime.stamp` draws on the Mac —
  // "3h" would say how urgent a row is but never what the clock said, and the owner asked for the
  // time a message arrived. The full reading goes in the tooltip.
  function shortStamp(when, now) {
    var day = 86400000;
    var midnight = function (date) {
      return new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime();
    };
    var days = Math.round((midnight(now) - midnight(when)) / day);
    if (days <= 0) {
      return when.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
    }
    if (days === 1) return "Yesterday";
    if (days < 7) return when.toLocaleDateString([], { weekday: "short" });
    if (when.getFullYear() === now.getFullYear()) {
      return when.toLocaleDateString([], { day: "numeric", month: "short" });
    }
    return when.toLocaleDateString([], { day: "numeric", month: "short", year: "numeric" });
  }

  var rowStamps = document.querySelectorAll("time[data-rel]");
  for (var r = 0; r < rowStamps.length; r++) {
    var at = parseFloat(rowStamps[r].getAttribute("data-at"));
    if (!at) continue;
    var then = new Date(at * 1000);
    if (isNaN(then.getTime())) continue;
    var now = new Date();
    rowStamps[r].textContent = shortStamp(then, now);
    rowStamps[r].setAttribute("title", then.toLocaleString(undefined, {
      year: "numeric", month: "short", day: "2-digit", hour: "2-digit", minute: "2-digit"
    }));
  }

  // A message's verbs, delegated because the transcript is replaced by a reload and appended to by
  // the stream. Both are real here: copy puts the message's own words on the clipboard (the
  // module's clipboard API where the page is a secure context, the platform's own command where not),
  // and reply puts them back in the composer as a quote — the Mac's Reply, for a page whose
  // composer is a plain textarea.
  function legacyCopy(text) {
    var area = document.createElement("textarea");
    area.value = text;
    area.setAttribute("readonly", "");
    area.className = "copy-buffer";
    document.body.appendChild(area);
    area.select();
    var copied = false;
    try { copied = document.execCommand("copy"); } catch (error) { copied = false; }
    document.body.removeChild(area);
    return copied;
  }

  function copyText(text) {
    if (navigator.clipboard && navigator.clipboard.writeText) {
      return navigator.clipboard.writeText(text).then(function () { return true; })
        .catch(function () { return legacyCopy(text); });
    }
    return Promise.resolve(legacyCopy(text));
  }

  // A shared file's Copy link: the button carries the URL the host answered, so the clipboard gets
  // exactly the signed address and the page never reconstructs one from a bot name.
  document.addEventListener("click", function (event) {
    var button = event.target && event.target.closest ? event.target.closest("[data-copy-url]") : null;
    if (!button) return;
    copyText(button.getAttribute("data-copy-url") || "").then(function (copied) {
      if (!copied) return;
      var was = button.textContent;
      button.textContent = "Copied";
      button.setAttribute("data-done", "1");
      window.setTimeout(function () {
        button.textContent = was;
        button.removeAttribute("data-done");
      }, 1400);
    });
  });

  // A fenced code block's own Copy: the `<code>` node is the only copy of the text, so the button
  // cannot disagree with what lands on the clipboard. Handled first, because a code block lives
  // inside a message row and the message verb below would otherwise copy the whole message.
  document.addEventListener("click", function (event) {
    var button = event.target && event.target.closest ? event.target.closest("[data-action=\"copy-code\"]") : null;
    if (!button) return;
    var block = button.closest(".md-code");
    var code = block ? block.querySelector("code") : null;
    if (!code) return;
    copyText(code.textContent || "").then(function (copied) {
      if (!copied) return;
      var label = button.querySelector("span");
      var was = label ? label.textContent : "";
      button.setAttribute("data-done", "1");
      if (label) label.textContent = "Copied";
      window.setTimeout(function () {
        button.removeAttribute("data-done");
        if (label) label.textContent = was;
      }, 1400);
    });
  });

  // Read aloud: the Mac's one button, on the browser's own voice. `speechSynthesis` speaks the
  // stored words — the row's own `data-text`, the same source the Mac reads — and the button becomes
  // Stop while it does. Where the API does not exist the server's `hidden` stands and nothing here
  // runs, so a browser without it never meets a dead control.
  var speech = window.speechSynthesis;
  var speakingButton = null;
  function stopSpeech() {
    if (speech) speech.cancel();
    if (!speakingButton) return;
    speakingButton.removeAttribute("data-done");
    var label = speakingButton.querySelector(".label");
    if (label) label.textContent = "Read";
    speakingButton.setAttribute("title", "Read this message aloud");
    speakingButton.setAttribute("aria-label", "Read this message aloud");
    speakingButton = null;
  }
  function speakMessage(button, row) {
    if (!speech) return;
    var words = (row.getAttribute("data-text") || "").trim();
    if (!words) return;
    if (speakingButton === button) { stopSpeech(); return; }
    stopSpeech();
    var utterance = new SpeechSynthesisUtterance(words);
    utterance.onend = function () { if (speakingButton === button) stopSpeech(); };
    utterance.onerror = utterance.onend;
    speakingButton = button;
    var label = button.querySelector(".label");
    if (label) label.textContent = "Stop";
    button.setAttribute("data-done", "1");
    button.setAttribute("title", "Stop reading this message");
    button.setAttribute("aria-label", "Stop reading this message");
    speech.speak(utterance);
  }

  document.addEventListener("click", function (event) {
    var button = event.target && event.target.closest ? event.target.closest("[data-action]") : null;
    if (!button) return;
    var row = button.closest(".msg");
    if (!row) return;
    // The whole message, not the preview: Reply quotes what was said, and Copy copies it — the
    // stored words on `data-text`, which is what the Mac copies too, not the drawn text with its
    // code labels and table pipes mixed in. The full body is in the DOM even while the clamp has it
    // folded away.
    var body = row.querySelector(".full") || row.querySelector(".body") || row.querySelector(".bubble");
    var words = row.getAttribute("data-text");
    if (words === null) words = body ? body.textContent : "";
    if (button.getAttribute("data-action") === "speak") {
      speakMessage(button, row);
    } else if (button.getAttribute("data-action") === "copy") {
      copyText(words).then(function (copied) {
        if (!copied) return;
        var label = button.querySelector("span");
        var was = label ? label.textContent : "";
        button.setAttribute("data-done", "1");
        if (label) label.textContent = "Copied";
        window.setTimeout(function () {
          button.removeAttribute("data-done");
          if (label) label.textContent = was;
        }, 1400);
      });
    } else if (button.getAttribute("data-action") === "reply") {
      var field = document.querySelector('#composer textarea');
      if (!field || field.disabled) return;
      var quote = words.split("\n").map(function (line) { return "> " + line; }).join("\n");
      field.value = quote + "\n\n";
      field.focus();
      if (field.setSelectionRange) field.setSelectionRange(field.value.length, field.value.length);
      field.dispatchEvent(new Event("input", { bubbles: true }));
    }
  });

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

  // ---- the bar's floor ------------------------------------------------------
  // The transcript must never be painted under the composer. The bar's real height is measured —
  // it is not a constant: a draft that wraps to four lines makes it taller, the phone's safe-area
  // inset adds a strip, the rail folding narrows the column and wraps the row — and handed to the
  // stylesheet as `--composer-space`, which the scroll port adds to its own bottom padding and
  // scroll padding. Where the layout already ends the port above the bar the measurement is 0 and
  // nothing is wasted; where a bar settles over the rows it is the bar's own height, so the newest
  // row can always be brought fully above it.
  var composerBox = document.querySelector(".composer");

  function reserveComposer() {
    // Only a page whose transcript has its own port has room to reserve; a page that scrolls as a
    // document is not this app's shape (`body`/`html` are a `100dvh` frame).
    if (!composerBox || scroller === document.documentElement) return;
    var bar = composerBox.getBoundingClientRect();
    var port = scroller.getBoundingClientRect();
    var space = Math.max(0, Math.round(port.bottom - bar.top));
    document.documentElement.style.setProperty("--composer-space", space + "px");
  }

  // Whether the reader is at the newest row. Follows growth only while this is true: someone who
  // scrolled up to read is never yanked back down by an answer arriving behind them.
  var pinned = true;
  // One follow in flight, and a chunk that arrives during one is swallowed rather than queued —
  // the Mac's `TranscriptTailFollow`, in the browser. Without it a streaming reply asks for a
  // smooth scroll per token and the transcript never settles.
  var following = false;
  var owedFollow = false;
  // A scroll this script asked for; its own scroll events are not the reader's.
  var oursUntil = 0;

  function distanceFromEnd() {
    return Math.max(0, scroller.scrollHeight - scroller.clientHeight - scroller.scrollTop);
  }

  function atBottom() {
    return distanceFromEnd() < 48;
  }

  // One smooth scroll to the newest row, and one catch-up if content grew while it was running.
  // `false` is a landing or a resize: those move at once, because an animation there reads as a
  // scroll the reader did not ask for.
  function followToEnd(smooth) {
    pinned = true;
    if (following) {
      owedFollow = true;
      return;
    }
    var target = scroller.scrollHeight - scroller.clientHeight;
    if (Math.abs(target - scroller.scrollTop) < 1) return;
    following = true;
    owedFollow = false;
    oursUntil = Date.now() + 120;
    if (!smooth) {
      scroller.scrollTop = target;
      following = false;
      pinned = true;
      return;
    }
    var settled = false;
    var settle = function () {
      if (settled) return;
      settled = true;
      scroller.removeEventListener("scrollend", settle);
      following = false;
      if (owedFollow) {
        owedFollow = false;
        followToEnd(true);
      }
    };
    // `scrollend` where the browser has it; a timer is the fallback so a follow can never be left
    // in flight forever and swallow every later chunk.
    scroller.addEventListener("scrollend", settle);
    scroller.scrollTo({ top: target, behavior: "smooth" });
    window.setTimeout(settle, 700);
  }

  // The reader took the position back: a wheel, a finger, an arrow key. The follow in flight (if
  // any) is abandoned and nothing queues from it.
  function releaseScroll() {
    following = false;
    owedFollow = false;
    oursUntil = 0;
  }

  scroller.addEventListener("scroll", function () {
    if (following || Date.now() < oursUntil) return;
    pinned = atBottom();
  }, { passive: true });
  scroller.addEventListener("wheel", releaseScroll, { passive: true });
  scroller.addEventListener("touchstart", releaseScroll, { passive: true });
  scroller.addEventListener("pointerdown", releaseScroll, { passive: true });
  window.addEventListener("keydown", function (event) {
    if (event.key === "PageUp" || event.key === "PageDown" || event.key === "Home"
        || event.key === "End" || event.key === "ArrowUp" || event.key === "ArrowDown") {
      releaseScroll();
    }
  });

  // A landing: the transcript moves to its newest row at once, then refines once the bar and the
  // rows have their real heights. Images, faces and `blocks.js` cards that land after that are
  // followed by the observer below, and `load` takes one more look for a layout that settled late.
  function landOnNewest() {
    reserveComposer();
    // The first move is synchronous: a deferred script runs with the document parsed, and a frame
    // showing the top of a long conversation before the jump is the flash the owner would read as
    // "my message is somewhere far below". The frames after it are the refinement — they move once
    // the bar and the rows have their real heights.
    scroller.scrollTop = scroller.scrollHeight;
    pinned = true;
    var jump = function () {
      reserveComposer();
      scroller.scrollTop = scroller.scrollHeight;
      pinned = true;
    };
    window.requestAnimationFrame(function () { window.requestAnimationFrame(jump); });
  }

  // Content grew: a streaming chunk, a card drawn after the load, a face that decoded late.
  function contentGrew() {
    if (!pinned) return;
    followToEnd(true);
  }

  // Every way the room the bar takes can change. A phone turning, the window dragged, the rail
  // folded, the keyboard opening, a draft wrapped to another line: re-measure, and a reader who was
  // at the newest row stays there — but do not leave a stale padding behind.
  function watch(node, onResize) {
    if (!node || typeof window.ResizeObserver !== "function") return;
    new window.ResizeObserver(onResize).observe(node);
  }
  watch(composerBox, function () {
    reserveComposer();
    if (pinned) followToEnd(false);
  });
  watch(document.querySelector(".chat-inner"), function () { contentGrew(); });
  window.addEventListener("resize", function () {
    reserveComposer();
    if (pinned) followToEnd(false);
  });
  if (window.visualViewport) {
    window.visualViewport.addEventListener("resize", function () {
      reserveComposer();
      if (pinned) followToEnd(false);
    });
  }

  // The browser's own scroll restoration would put a Back press back where the reader *was* — a
  // position that predates the newest row. Where this page opens is the script's to decide.
  if (window.history && "scrollRestoration" in window.history) {
    window.history.scrollRestoration = "manual";
  }

  // `1.2k` — the server prints the same thing (`count_short`), so a reload cannot change the number
  // the stream just drew.
  function shortCount(value) {
    value = Math.max(0, value | 0);
    if (value < 1000) return String(value);
    if (value < 1000000) {
      var thousands = value / 1000;
      return (thousands >= 100 ? thousands.toFixed(0) : thousands.toFixed(1)) + "k";
    }
    // Rounded to a tenth first, so a 1 048 576-token window reads `1M` beside a `123k` numerator.
    var millions = Math.round((value / 1000000) * 10) / 10;
    return (millions % 1 === 0 ? millions.toFixed(0) : millions.toFixed(1)) + "M";
  }

  // The counter is a gauge — `used/window` — not a session total. The window is the model's own,
  // written onto the element by the server; a turn updates the numerator and leaves the denominator.
  // A numerator past the window is drawn at limit (`over 1M`) rather than as an impossible pair: a
  // driver that reports a running session total must not make the row read `9.5M/1M`.
  function setContext(used, window) {
    var node = document.getElementById("session-tokens");
    if (!node) return;
    var limit = window > 0 ? window : parseInt(node.getAttribute("data-window") || "0", 10);
    if (limit > 0 && used > limit) {
      node.textContent = "over " + shortCount(limit);
      return;
    }
    node.textContent = limit > 0 ? shortCount(used) + "/" + shortCount(limit) : shortCount(used);
  }

  function notice(text, bad) {
    var box = document.createElement("div");
    box.className = "notice" + (bad ? " bad" : "");
    box.textContent = text;
    var main = document.querySelector(".thread");
    if (main && main.parentNode) main.parentNode.insertBefore(box, main);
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

  if (thread) {
    var bot = thread.getAttribute("data-bot");
    var turn = thread.getAttribute("data-turn");
    // Opening a conversation lands on its newest row — the owner's message after a send, whose
    // reply then starts directly beneath it. `load` is the second look: a face, an image or a
    // block card that arrives after the first pass would otherwise push the newest row down
    // again, which is the scroll the owner was doing by hand after every message.
    landOnNewest();
    window.addEventListener("load", function () { if (pinned) followToEnd(false); });

    var bubble = document.getElementById("stream-bubble");
    var streamStatus = document.getElementById("stream-status");
    if (turn) {
      var source = new EventSource("/app/bots/" + encodeURIComponent(bot) + "/events/" + encodeURIComponent(turn), { withCredentials: true });
      var finished = false;
      var lastAnnouncedTool = "";

      var finish = function (statusText) {
        if (finished) return;
        finished = true;
        if (streamStatus && statusText) streamStatus.textContent = statusText;
        var streamRow = document.getElementById("stream");
        if (streamRow) streamRow.classList.add("complete");
        source.close();
        // The conversation is the record: reload it rather than trusting anything the stream built.
        window.setTimeout(function () { window.location.replace("/app/bots/" + encodeURIComponent(bot)); }, 1000);
      };

      source.addEventListener("turn", function (message) {
        var event;
        try { event = JSON.parse(message.data); } catch (error) { return; }
        var keep = atBottom();
        if (streamStatus && !streamStatus.textContent) {
          if (event.type === "approval") streamStatus.textContent = "The bot needs your approval.";
          else if (event.type === "update") streamStatus.textContent = "The bot is responding.";
        }
        if (streamStatus && event.type === "update" && event.kind &&
            event.kind.indexOf("tool_call") === 0) {
          var toolUpdate = event.update || {};
          var toolName = toolUpdate.title || toolUpdate.name || "";
          if (toolName && toolName !== lastAnnouncedTool) {
            streamStatus.textContent = "The bot is using " + toolName + ".";
            lastAnnouncedTool = toolName;
          }
        }

        if (event.type === "update" && event.kind === "agent_message_chunk" && event.text && bubble) {
          if (streamStatus && !streamStatus.textContent) streamStatus.textContent = "The bot is responding.";
          bubble.appendChild(document.createTextNode(event.text));
          if (keep) followToEnd(true);
        } else if (event.type === "approval") {
          approvalCard(bot, event.key);
        } else if (event.type === "approval_expired") {
          notice("An approval request expired unanswered; the turn was told no.", true);
          var stale = document.getElementById("approval-" + event.key);
          if (stale && stale.parentNode) stale.parentNode.removeChild(stale);
        } else if (event.type === "error") {
          notice(event.message || "The turn failed.", true);
          finish("The response failed.");
        } else if (event.type === "turn_done") {
          // How full the context is, before the reload that shows the same numbers from the store:
          // the gauge moves the moment the answer lands rather than a beat later.
          if (event.usage && typeof event.usage.context_used === "number") {
            setContext(event.usage.context_used, event.usage.context_max);
          }
          finish("The response is complete.");
        }
      });

      source.onerror = function () {
        if (finished) return;
        if (source.readyState === EventSource.CLOSED) {
          // The turn's own log is bounded, and a tab restored from the background can reconnect
          // after its terminal event rolled out. The page is the authority on "still answering"
          // (`Web::turns` in the server render), so reload it instead of leaving "Answering…" over
          // a turn the host finished. This used to be a notice, and the index stayed busy.
          finished = true;
          if (streamStatus) streamStatus.textContent = "The response has ended.";
          window.setTimeout(function () { window.location.replace("/app/bots/" + encodeURIComponent(bot)); }, 1000);
        }
      };
    }

    var composer = document.getElementById("composer");
    if (composer) {
      var box = composer.querySelector("textarea");
      if (box) {
        // The Mac's ceiling, `Geometry.composerTextMaxHeight`, read from the stylesheet so the two
        // clients cannot disagree: past it the field scrolls inside itself rather than eating the
        // conversation.
        var capped = parseFloat(getComputedStyle(document.documentElement)
          .getPropertyValue("--composer-text-max")) || 100;
        var grow = function () {
          box.style.height = "auto";
          // scrollHeight excludes the border, and the box is border-box: +2 keeps a grown box from
          // growing a scrollbar for its own border.
          var wanted = Math.min(box.scrollHeight + 2, capped);
          box.style.height = wanted + "px";
          box.style.overflowY = box.scrollHeight + 2 > capped ? "auto" : "hidden";
        };
        box.addEventListener("input", grow);
        box.addEventListener("keydown", function (event) {
          // Enter sends, Shift+Enter is the browser's own newline, and an IME's composition Enter is
          // the IME's. An empty field sends nothing, the way the Mac's arrow is disabled then.
          if (event.key === "Enter" && !event.shiftKey && !event.isComposing) {
            event.preventDefault();
            if (box.value.trim()) composer.requestSubmit();
          }
        });
        grow();
      }

      // Dictation: the browser's own recogniser, revealed only where one exists. It types into the
      // field at the caret — a space between neighbours, the input event dispatched so the field
      // grows — and Enter stays the send key: the text arrives in the box, never as a submit.
      var Recognition = window.SpeechRecognition || window.webkitSpeechRecognition;
      var dictate = composer.querySelector("[data-action=\"dictate\"]");
      if (Recognition && dictate && box) {
        dictate.hidden = false;
        var listening = false;
        var recognizer = new Recognition();
        recognizer.continuous = false;
        recognizer.interimResults = false;
        recognizer.lang = document.documentElement.lang || navigator.language || "en-US";
        var setListening = function (on) {
          listening = on;
          if (on) {
            dictate.setAttribute("data-listening", "1");
            dictate.setAttribute("aria-label", "Stop dictating");
            dictate.setAttribute("title", "Stop dictating");
          } else {
            dictate.removeAttribute("data-listening");
            dictate.setAttribute("aria-label", "Dictate a message");
            dictate.setAttribute("title", "Dictate a message");
          }
        };
        var insertAtCaret = function (words) {
          var text = words.trim();
          if (!text) return;
          var start = typeof box.selectionStart === "number" ? box.selectionStart : box.value.length;
          var end = typeof box.selectionEnd === "number" ? box.selectionEnd : start;
          var before = box.value.slice(0, start);
          var after = box.value.slice(end);
          var lead = before && !/\s$/.test(before) ? " " : "";
          var tail = after && !/^\s/.test(after) ? " " : "";
          box.value = before + lead + text + tail + after;
          var caret = (before + lead + text).length;
          box.focus();
          if (box.setSelectionRange) box.setSelectionRange(caret, caret);
          box.dispatchEvent(new Event("input", { bubbles: true }));
        };
        recognizer.onstart = function () { setListening(true); };
        recognizer.onend = function () { setListening(false); };
        recognizer.onerror = function () { setListening(false); };
        recognizer.onresult = function (event) {
          var heard = "";
          for (var r = event.resultIndex; r < event.results.length; r++) {
            heard += event.results[r][0].transcript;
          }
          insertAtCaret(heard);
        };
        dictate.addEventListener("click", function () {
          if (listening) {
            try { recognizer.stop(); } catch (error) { setListening(false); }
            return;
          }
          try { recognizer.start(); } catch (error) { setListening(false); }
        });
      }
    }
  }

  // The bot's screen, on `/app/bots/{bot}/computer`. The server draws the frame it had as a plain
  // `<img>` and this swaps that source every two seconds; a screen that was up but had not drawn yet
  // arrives as a `[data-screen-wait]` note, and the first frame found replaces the note with the
  // picture. Nothing is parsed: the source is the route the server wrote onto the element.
  var frameImg = document.querySelector("img[data-screen]");
  var waitingBox = document.querySelector("[data-screen-wait]");
  var screenState = document.getElementById("screen-state");
  var frameUrl = frameImg
    ? frameImg.getAttribute("data-screen")
    : waitingBox
      ? waitingBox.getAttribute("data-screen-wait")
      : null;

  if (frameUrl) {
    var tick = 0;
    // A picture that cannot be fetched is hidden rather than drawn broken: the line under it says
    // what happened, and the next tick that answers puts the picture back.
    var watchFrame = function (picture) {
      picture.addEventListener("error", function () {
        picture.hidden = true;
        if (screenState) {
          screenState.textContent = "The screen did not answer. The picture is hidden until it does.";
        }
      });
      picture.addEventListener("load", function () {
        picture.hidden = false;
        if (screenState) screenState.textContent = "";
      });
    };
    if (frameImg) watchFrame(frameImg);
    var pollScreen = function () {
      // A hidden tab has nobody looking at the screen: no frames are asked for while it is hidden.
      if (document.hidden) return;
      tick += 1;
      var next = frameUrl + (frameUrl.indexOf("?") === -1 ? "?" : "&") + "frame=" + tick;
      if (frameImg) {
        frameImg.src = next;
        return;
      }
      // Starting: the picture is loaded detached and put on the page only once it exists, so the
      // note stays "starting…" for exactly as long as that is true.
      var arriving = new Image();
      arriving.onload = function () {
        arriving.className = "screen";
        arriving.setAttribute("data-screen", frameUrl);
        arriving.setAttribute("alt", "The bot's screen");
        if (waitingBox && waitingBox.parentNode) {
          waitingBox.parentNode.replaceChild(arriving, waitingBox);
        }
        watchFrame(arriving);
        frameImg = arriving;
        waitingBox = null;
      };
      arriving.src = next;
    };
    window.setInterval(pollScreen, 2000);
  }

  // Take-over input, on the same page. The server draws the picture only when the host can take
  // input, and puts the lease cookie's owner beside it as `data-holds`. A press is refused before it
  // is sent unless this browser holds the lease — and the host checks again, so a page that lies
  // about `data-holds` still gets one refusal sentence rather than a silent drop.
  var screenInput = document.getElementById("screen-input");
  if (screenInput) {
    var inputState = document.getElementById("screen-input-state");
    var inputUrl = screenInput.getAttribute("data-input-url");
    var leaseUrl = screenInput.getAttribute("data-lease-url");
    var csrf = screenInput.getAttribute("data-csrf") || "";
    var holdsScreen = screenInput.getAttribute("data-holds") === "1";
    var screenWidth = parseInt(screenInput.getAttribute("data-width"), 10) || 0;
    var screenHeight = parseInt(screenInput.getAttribute("data-height"), 10) || 0;
    var picture = function () {
      return screenInput.querySelector("img.screen");
    };
    var sayInput = function (text) {
      if (inputState) inputState.textContent = text;
    };
    var sendPress = function (event) {
      if (!holdsScreen) {
        sayInput("This browser does not have the screen. Press Take over first, then try again.");
        return false;
      }
      event._csrf = csrf;
      fetch(inputUrl, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(event)
      })
        .then(function (response) {
          return response.json().then(function (payload) {
            return { ok: response.ok, detail: payload && payload.detail };
          });
        })
        .then(function (result) {
          if (!result.ok) sayInput(result.detail || "The host refused that press.");
          else if (inputState) inputState.textContent = "This browser has the screen. Click or type on the picture.";
        })
        .catch(function () {
          sayInput("The host did not answer, so the press was not sent.");
        });
      return true;
    };
    // The picture is scaled to the page, so a press is turned back into the screen's own pixels:
    // the frame's displayed rectangle against the real geometry the status named (the frame's own
    // size when the status did not name one).
    var screenPoint = function (event) {
      var image = picture();
      var rect = image ? image.getBoundingClientRect() : null;
      var width = screenWidth || (image ? image.naturalWidth : 0);
      var height = screenHeight || (image ? image.naturalHeight : 0);
      if (!rect || !rect.width || !rect.height || !width || !height) return null;
      var x = Math.round(((event.clientX - rect.left) / rect.width) * width);
      var y = Math.round(((event.clientY - rect.top) / rect.height) * height);
      if (x < 0 || y < 0 || x >= width || y >= height) return null;
      return { x: x, y: y };
    };
    // Listeners live on the wrapper, not the picture: while the screen is starting there is no
    // picture yet, and the first frame replaces the note inside the wrapper without rebinding.
    screenInput.addEventListener("mousedown", function (event) {
      event.preventDefault();
      screenInput.focus();
      if (!picture()) {
        sayInput("The screen has not drawn its first frame yet.");
        return;
      }
      var point = screenPoint(event);
      if (!point) {
        sayInput("That press was outside the picture, so nothing was sent.");
        return;
      }
      var button = event.button === 2 ? 3 : event.button === 1 ? 2 : 1;
      sendPress({ kind: "pointer", x: point.x, y: point.y, button: button, click: true });
    });
    // A right press is a button-3 event, not the browser's menu.
    screenInput.addEventListener("contextmenu", function (event) {
      if (event.target.closest && event.target.closest("img.screen")) event.preventDefault();
    });
    // Non-printable keys the screen can act on. A printable key travels as its own character, so
    // the host's `keysym_for` does the mapping and a letter is the letter the reader pressed.
    var namedKeys = {
      Enter: 0xff0d, Backspace: 0xff08, Tab: 0xff09, Escape: 0xff1b,
      ArrowLeft: 0xff51, ArrowUp: 0xff52, ArrowRight: 0xff53, ArrowDown: 0xff54,
      Delete: 0xffff, Home: 0xff50, End: 0xff57
    };
    screenInput.addEventListener("keydown", function (event) {
      if (event.ctrlKey || event.metaKey || event.altKey) return;
      if (event.key.length === 1) {
        event.preventDefault();
        sendPress({ kind: "key", text: event.key });
        return;
      }
      if (namedKeys[event.key] !== undefined) {
        event.preventDefault();
        sendPress({ kind: "key", keysym: namedKeys[event.key] });
      }
    });
    var handBack = function () {
      if (!holdsScreen) return;
      // Give it up before the page goes, so a closed tab cannot sit on the lease until it expires.
      holdsScreen = false;
      var form = "_csrf=" + encodeURIComponent(csrf) + "&action=release";
      if (navigator.sendBeacon) {
        navigator.sendBeacon(leaseUrl, new Blob([form], { type: "application/x-www-form-urlencoded" }));
      } else {
        fetch(leaseUrl, {
          method: "POST",
          keepalive: true,
          headers: { "Content-Type": "application/x-www-form-urlencoded" },
          body: form
        });
      }
    };
    window.addEventListener("pagehide", handBack);
    window.addEventListener("beforeunload", handBack);
    // A long session keeps the lease by renewing it. The host expires an abandoned one, so silence
    // here is a hand-back that nobody had to press.
    if (holdsScreen) {
      window.setInterval(function () {
        if (document.visibilityState === "hidden") return;
        fetch(leaseUrl, {
          method: "POST",
          keepalive: true,
          headers: { "Content-Type": "application/x-www-form-urlencoded" },
          body: "_csrf=" + encodeURIComponent(csrf) + "&action=acquire"
        });
      }, 60000);
    }
  }

  // Read aloud is only a control where the browser can actually speak: the server renders it
  // `hidden`, and this is the one place that reveals it. A browser without `speechSynthesis` never
  // shows the button, so it is absent rather than dead.
  if (speech && typeof window.SpeechSynthesisUtterance === "function") {
    var reads = document.querySelectorAll("[data-action=\"speak\"]");
    for (var i = 0; i < reads.length; i++) reads[i].hidden = false;
  } else {
    document.querySelectorAll("[data-action=\"speak\"]").forEach(function (node) {
      node.parentNode && node.parentNode.removeChild(node);
    });
  }

  // Group chats. Two jobs: the rail's unread marks, and a room's log arriving while it is read.
  //
  // Unread is this browser's fact, not the host's: the newest sequence number a room has is on its
  // row, and what this browser has seen is in `localStorage` under the host and the room — the same
  // device-local rule the palette and the pins follow. The dot is drawn `hidden` by the server, so a
  // browser with the script refused shows no mark rather than a mark that is always on.
  (function () {
    var host = window.location.host || "host";

    function key(room) {
      return "dunebot.room.seen." + host + "." + room;
    }

    function seen(room) {
      try { return parseInt(window.localStorage.getItem(key(room)) || "0", 10) || 0; }
      catch (error) { return 0; }
    }

    function clearRow(room) {
      var rows = document.querySelectorAll(".rail [data-room]");
      for (var i = 0; i < rows.length; i++) {
        if (rows[i].getAttribute("data-room") !== room) continue;
        rows[i].removeAttribute("data-unread");
        var dot = rows[i].querySelector(".row-unread");
        if (dot) dot.hidden = true;
      }
    }

    function markSeen(room, seq) {
      if (!room || !seq || seq <= seen(room)) return;
      try { window.localStorage.setItem(key(room), String(seq)); } catch (error) {}
      clearRow(room);
    }

    // Every rail row: unread when the room has moved past what this browser has seen. Runs on every
    // page, because the rail is on every page.
    var rows = document.querySelectorAll(".rail [data-latest-seq]");
    for (var r = 0; r < rows.length; r++) {
      var id = rows[r].getAttribute("data-room");
      var latest = parseInt(rows[r].getAttribute("data-latest-seq") || "0", 10) || 0;
      if (!id || latest <= seen(id)) continue;
      rows[r].setAttribute("data-unread", "1");
      var dot = rows[r].querySelector(".row-unread");
      if (dot) dot.hidden = false;
    }

    // A room's page. Opening it is reading it: the newest line the server drew is marked seen at
    // once, and the stream keeps marking as lines arrive, so a line said while the page is open is
    // never left unread behind it.
    var thread = document.querySelector("[data-room-id]");
    if (!thread) return;
    var room = thread.getAttribute("data-room-id");
    var since = parseInt(thread.getAttribute("data-room-latest") || "0", 10) || 0;
    markSeen(room, since);
    // A room opens on its newest line, the same landing a bot's conversation gets: without it the
    // log opens at its oldest line and the reply that is streaming is at the far end of a scroll.
    landOnNewest();
    window.addEventListener("load", function () { if (pinned) followToEnd(false); });

    // One line, built from elements and **text nodes**. The words are never handed to the HTML
    // parser here: the host's markdown renderer draws the transcript, and a line that arrives while
    // the page is open is drawn plainly until the next load renders it — the same rule the Mac
    // follows for a message still being streamed.
    function appendLine(line) {
      var mine = line.kind === "message.user";
      var system = line.kind === "message.system";
      var row = el("div", system ? "failure" : mine ? "msg user" : "msg assistant");
      row.setAttribute("data-role", system ? "system" : mine ? "user" : "bot");
      row.setAttribute("data-text", line.text || "");
      var head = el("div", system ? "failure-head" : "msg-head");
      var who = el("span", system ? "failure-label" : "who");
      who.textContent = system
        ? "No answer"
        : mine
          ? "you"
          : (line.actor && line.actor.label) || "Room";
      head.appendChild(who);
      row.appendChild(head);
      var body = el(system ? "p" : "div", system ? "md-p" : mine ? "bubble live" : "body live");
      body.textContent = line.text || "";
      row.appendChild(body);
      thread.appendChild(row);
    }

    var source = new EventSource(
      "/app/rooms/" + encodeURIComponent(room) + "/events?since=" + since,
      { withCredentials: true }
    );

    source.addEventListener("room", function (message) {
      var line;
      try { line = JSON.parse(message.data); } catch (error) { return; }
      if (!line || !line.kind) return;
      var keep = atBottom();
      var empty = thread.querySelector(".empty");
      if (empty && empty.parentNode) empty.parentNode.removeChild(empty);
      appendLine(line);
      if (line.seq) markSeen(room, line.seq);
      if (keep) followToEnd(true);
    });

    // The fan-out finished: the composer takes another line. The stream stays open, because a member
    // that missed its slice may still write its answer into the log.
    source.addEventListener("idle", function () {
      // Single quotes on purpose: this script is a raw Rust string, which ends at a double quote
      // followed by a hash — and a selector for the composer's id is exactly that pair.
      var box = document.querySelector('#composer textarea');
      var button = document.querySelector('#composer .send');
      if (box && box.disabled) {
        box.disabled = false;
        box.placeholder = "Message the group…";
      }
      if (button) button.disabled = false;
    });

    source.addEventListener("problem", function (message) {
      var payload;
      try { payload = JSON.parse(message.data); } catch (error) { return; }
      notice(payload && payload.detail ? payload.detail : "The room could not be read.", true);
    });

    // The stream's own ceiling, or a host that went away: a reload takes a fresh page and a fresh
    // cursor, which is cheaper to get right than resuming a connection that lost its place.
    source.addEventListener("end", function () {
      source.close();
      window.location.reload();
    });
  })();
})();

// The harness version board on the harness-login page. Each Update button starts one job and then
// asks for it every two seconds; the job is the record, so a slow `npm install` is a line that keeps
// moving rather than a request held open. The three paths below are the same three calls the apps
// make, behind this page's session instead of a device bearer. A refusal is the host's `detail`
// printed as it was written — never a status code, and never a sentence invented here.
(function () {
  var buttons = document.querySelectorAll("[data-harness-update]");
  if (!buttons.length) return;

  var POLL_MS = 2000;
  var DEADLINE_MS = 15 * 60 * 1000;
  var timers = [];
  var leaving = false;

  // Leaving the page stops every poll. The job keeps running on the host — that is the point of a
  // job id — but this page stops asking, and a tab that is gone owns no timer.
  function stopPolls() {
    leaving = true;
    for (var i = 0; i < timers.length; i++) window.clearTimeout(timers[i]);
    timers = [];
  }
  window.addEventListener("beforeunload", stopPolls);
  window.addEventListener("pagehide", stopPolls);

  function boardURL() { return "/app/harness"; }
  function updateURL(driver) {
    return boardURL() + "/" + encodeURIComponent(driver) + "/update";
  }
  function jobURL(driver, job) {
    return updateURL(driver) + "/" + encodeURIComponent(job);
  }

  function progress(driver) {
    return document.querySelector('[data-harness-progress="' + driver + '"]');
  }
  function installed(driver) {
    return document.querySelector('[data-harness-installed="' + driver + '"]');
  }
  function marker(driver) {
    return document.querySelector('[data-harness-marker="' + driver + '"]');
  }

  function say(driver, text, bad) {
    var line = progress(driver);
    if (!line) return;
    line.textContent = text;
    line.hidden = false;
    line.className = "harness-progress meta" + (bad ? " bad" : "");
  }

  function readJSON(response) {
    return response.json().catch(function () { return {}; }).then(function (body) {
      if (!response.ok) {
        throw new Error(body.detail || "The host did not say why it refused the request.");
      }
      return body;
    });
  }

  function post(url, body) {
    return fetch(url, {
      method: "POST",
      credentials: "same-origin",
      headers: {
        Accept: "application/json",
        "Content-Type": "application/x-www-form-urlencoded"
      },
      body: body
    }).then(readJSON);
  }

  function get(url) {
    return fetch(url, {
      credentials: "same-origin",
      headers: { Accept: "application/json" }
    }).then(readJSON);
  }

  // `from → to`, and whether any parked child was closed: the two facts a person needs after an
  // install, in the same words the app pane uses.
  function finished(job) {
    var moved = (job.from || "an earlier version") + " → " +
      (job.to || "a version the host did not print");
    if (!job.warm_closed) return "Updated " + moved + "; no warmed sessions were open.";
    return "Updated " + moved + "; " + job.warm_closed + " warmed " +
      (job.warm_closed === 1 ? "session was" : "sessions were") + " closed.";
  }

  // The board, read once more after an install: the version shown is the binary's new answer, not a
  // number this script carried from the job.
  function refresh(driver) {
    get(boardURL()).then(function (board) {
      var rows = board.drivers || [];
      for (var i = 0; i < rows.length; i++) {
        if (rows[i].id !== driver) continue;
        var number = installed(driver);
        // The normalised number is what takes a `v`; the raw `--version` line already carries a
        // tool name (`opencode v2.4.3`) and would read `vopencode v2.4.3`.
        if (number) {
          number.textContent = rows[i].version_number
            ? "v" + rows[i].version_number
            : (rows[i].version || "no version");
        }
        var state = marker(driver);
        if (!state) return;
        // The row names no upstream number: the marker carries the target, and the job's own line
        // keeps `from → to`. Nothing here has to keep a span in step with the board.
        if (rows[i].update_available === true) {
          var target = rows[i].relation === "behind-upstream" && rows[i].upstream_version
            ? rows[i].upstream_version
            : rows[i].built_version;
          state.textContent = "Update available" + (target ? " — " + target : "");
          state.className = "harness-marker available";
        } else if (rows[i].update_available === false) {
          state.textContent = "Up to date";
          state.className = "harness-marker current";
        }
        return;
      }
    }).catch(function () {
      // The job's own answer already landed; a board that cannot be read now changes no claim.
    });
  }

  function poll(driver, job, started) {
    if (leaving) return;
    if (Date.now() - started > DEADLINE_MS) {
      say(driver, "The host has not finished this update; the job is still " + job.id + ".", true);
      return;
    }
    get(jobURL(driver, job.id)).then(function (answer) {
      var next = answer.job || {};
      if (next.state === "done") {
        say(driver, finished(next), false);
        refresh(driver);
        return;
      }
      if (next.state === "failed") {
        // The installer's own words, or the host's: never a status code.
        say(driver, next.message || "The update failed; the host did not say why.", true);
        return;
      }
      var elapsed = Math.round((Date.now() - started) / 1000);
      say(driver, "Installing — " + (next.message || "working") + " · " + elapsed + " s", false);
      var timer = window.setTimeout(function () { poll(driver, next, started); }, POLL_MS);
      timers.push(timer);
    }).catch(function (error) {
      say(driver, error.message, true);
    });
  }

  for (var i = 0; i < buttons.length; i++) {
    buttons[i].addEventListener("click", function () {
      var button = this;
      var driver = button.getAttribute("data-driver");
      var csrf = button.getAttribute("data-csrf") || "";
      button.disabled = true;
      say(driver, "Installing — starting", false);
      post(updateURL(driver), "_csrf=" + encodeURIComponent(csrf)).then(function (answer) {
        var job = answer.job;
        if (!job || !job.id) throw new Error("The host accepted the press but answered no job.");
        poll(driver, job, Date.now());
      }).catch(function (error) {
        button.disabled = false;
        say(driver, error.message, true);
      });
    });
  }
})();
// The model picker is a `<details>` popover: Escape and a press outside close it, the way the Mac's
// sheet does, and a long catalogue gets a filter field that hides rows by their name and note. Both
// are enhancement only — the list and Use still post with the script refused.
(function () {
  document.addEventListener("click", function (event) {
    var open = document.querySelectorAll("details[open]");
    for (var i = 0; i < open.length; i++) {
      if (!open[i].contains(event.target)) open[i].removeAttribute("open");
    }
  });
  document.addEventListener("keydown", function (event) {
    var field = event.target;
    if (field && field.hasAttribute && field.hasAttribute("data-model-search") && event.key === "Enter") {
      // Enter in the filter is "I have found it", not "post the message form": submit nothing from
      // here. The row's own `Use` is the one action, and the radio keeps the choice.
      event.preventDefault();
      return;
    }
    if (event.key !== "Escape") return;
    var open = document.querySelectorAll("details[open]");
    for (var i = 0; i < open.length; i++) open[i].removeAttribute("open");
  });
  document.addEventListener("input", function (event) {
    var field = event.target;
    if (!field || !field.hasAttribute || !field.hasAttribute("data-model-search")) return;
    var menu = field.closest(".model-menu");
    if (!menu) return;
    var query = field.value.trim().toLowerCase();
    var rows = menu.querySelectorAll("[data-model-option]");
    for (var i = 0; i < rows.length; i++) {
      var words = (rows[i].getAttribute("data-search") || "").toLowerCase();
      rows[i].hidden = query !== "" && words.indexOf(query) < 0;
    }
  });
  // A settings editor starts at its nine-line floor and grows with what is typed; the stylesheet's
  // min-height is the same floor where there is no script.
  var editors = document.querySelectorAll(".settings-row textarea");
  for (var e = 0; e < editors.length; e++) {
    (function (area) {
      area.addEventListener("input", function () {
        area.style.height = "auto";
        area.style.height = Math.max(area.scrollHeight + 2, 180) + "px";
      });
    })(editors[e]);
  }
})();
"#;

/// `(bytes, content-type)` for one asset name, or `None` for anything not in the table.
pub fn get(name: &str) -> Option<(&'static str, &'static str)> {
    match name {
        "app.css" => Some((CSS, "text/css; charset=utf-8")),
        "app.js" => Some((JS, "text/javascript; charset=utf-8")),
        "blocks.js" => Some((BLOCKS_JS, "text/javascript; charset=utf-8")),
        "mark.svg" => Some((MARK, "image/svg+xml")),
        "mark-blink.svg" => Some((MARK_BLINK, "image/svg+xml")),
        _ => None,
    }
}

/// The assets an operator may replace from `<home>/web/` on a running host (see `overrides.rs`):
/// the stylesheet and the two scripts — the files a UI fix touches. The brand marks are not here
/// on purpose: an SVG is not a fix lane, and the favicon must keep matching the build.
pub const OVERRIDABLE: [(&str, &str, &str); 3] = [
    ("app.css", CSS, "text/css; charset=utf-8"),
    ("app.js", JS, "text/javascript; charset=utf-8"),
    ("blocks.js", BLOCKS_JS, "text/javascript; charset=utf-8"),
];

/// `(name, compiled bytes, content-type)` for one overridable asset, or `None`.
///
/// The name is returned too so a caller can key a cache on the table's own `&'static str` instead
/// of on a request string it would have to leak.
pub fn overridable(name: &str) -> Option<(&'static str, &'static str, &'static str)> {
    OVERRIDABLE
        .iter()
        .find(|(asset, _, _)| *asset == name)
        .copied()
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

    /// Every type the host validates has a renderer on the page: one table in Rust, one in the
    /// script, and this is the test that keeps them from drifting apart.
    #[test]
    fn every_block_type_the_host_validates_has_a_renderer() {
        for kind in crate::cards::BLOCK_TYPES {
            let key = format!("\"{kind}\":");
            assert!(
                BLOCKS_JS.contains(&key),
                "blocks.js has no renderer for `{kind}` — the host would accept a card the page cannot draw"
            );
        }
        assert_eq!(
            get("blocks.js").map(|(_, kind)| kind),
            Some("text/javascript; charset=utf-8")
        );
    }

    /// A bot's string is never parsed as markup: `textContent` or a node, and nothing else.
    #[test]
    fn the_block_renderer_never_parses_a_string_as_markup() {
        for forbidden in ["innerHTML =", "innerHTML=", "insertAdjacentHTML", "outerHTML", "document.write"] {
            assert!(!BLOCKS_JS.contains(forbidden), "blocks.js uses {forbidden}");
        }
        // The one absolute URL in the script is the SVG namespace, which is an identifier and not a
        // request: anything else would be a second origin the CSP forbids anyway.
        for line in BLOCKS_JS.lines() {
            for needle in ["http://", "https://"] {
                if let Some(at) = line.find(needle) {
                    assert!(
                        line[at..].starts_with("http://www.w3.org/2000/svg"),
                        "blocks.js reaches another host: {line}"
                    );
                }
            }
        }
    }

    /// The function body of `name` in the script, from its `function` declaration to its closing
    /// brace. Counting braces is enough for a file whose strings name no brace, and it is the only
    /// way to read one renderer without reading all 2 000 lines around it.
    fn function_body<'a>(source: &'a str, name: &str) -> &'a str {
        let start = source
            .find(&format!("function {name}("))
            .unwrap_or_else(|| panic!("blocks.js has no `{name}`"));
        let open = start + source[start..].find('{').expect("a function opens a brace");
        let mut depth = 0usize;
        for (at, character) in source[open..].char_indices() {
            match character {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return &source[open..open + at];
                    }
                }
                _ => {}
            }
        }
        panic!("`{name}` never closes");
    }

    /// The three `card.v1` kinds the apps draw have a renderer on the page, each drawn in the shell
    /// its layout is pinned by — and the server's list of those kinds is the script's own table, so
    /// a slot cannot promise a card the page will not draw.
    #[test]
    fn every_native_card_kind_has_a_renderer_on_the_page() {
        for (kind, function, class) in [
            ("approval", "drawApproval", "card-approval"),
            ("task", "drawTask", "card-task"),
            ("draft-email", "drawDraft", "card-draft"),
        ] {
            assert!(
                BLOCKS_JS.contains(&format!("\"{kind}\": {function}")),
                "blocks.js has no `{kind}` in its card table — the host would accept a card the page cannot draw"
            );
            let body = function_body(BLOCKS_JS, function);
            assert!(body.contains(class), "`{kind}` is not drawn with `{class}`");
        }
        for kind in crate::web::BROWSER_CARD_KINDS {
            assert!(
                BLOCKS_JS.contains(&format!("\"{kind}\":")),
                "the slot promises `{kind}` and blocks.js has no renderer for it"
            );
        }
        // A kind this build does not draw keeps the one sentence the server already wrote.
        assert!(BLOCKS_JS.contains("\"Card not available\""), "an unknown kind keeps its line");
    }

    /// An approval's (and a task's) button sends the action's own `send` text as a chat message,
    /// through the composer's form — the page never answers a host-side card itself.
    #[test]
    fn an_approval_action_is_sent_as_the_message_it_carries() {
        let actions = function_body(BLOCKS_JS, "actionRow");
        assert!(actions.contains("word(action.send)"), "a button reads its own `send` text");
        assert!(actions.contains("sendAsMessage(send)"), "the press sends that exact text");
        assert!(!actions.contains("fetch("), "the page does not answer the card itself");
        let send = function_body(BLOCKS_JS, "sendAsMessage");
        assert!(send.contains("box.value = words"), "the text goes into the composer's field");
        assert!(
            send.contains("composer.requestSubmit()"),
            "and is sent by the composer's own form, not a second transport"
        );
    }

    /// A draft-email shows its subject, recipients and message, and offers Copy — never a form that
    /// posts and never a send.
    #[test]
    fn a_draft_email_is_copied_and_never_sent() {
        let draft = function_body(BLOCKS_JS, "drawDraft");
        for pinned in ["card-draft", "card-copy", "card-mail-body", "Draft email"] {
            assert!(draft.contains(pinned), "a draft's layout is missing `{pinned}`");
        }
        // The subject is the heading and the two recipient rows are the card's own label/value
        // row, so the page and the Mac name the same three values in the same order.
        assert!(draft.contains("cardHeading(card)"), "a draft is headed by its subject");
        for pinned in ["cardRow(\"To\"", "cardRow(\"Cc\""] {
            assert!(draft.contains(pinned), "a draft is missing its `{pinned}` row");
        }
        assert!(
            function_body(BLOCKS_JS, "cardRow").contains("card-row"),
            "the label/value row is drawn with `card-row`"
        );
        for forbidden in ["el(\"form\"", "<form", "method", "action=", "submit", "sendAsMessage"] {
            assert!(!draft.contains(forbidden), "a draft draws no form that posts: found {forbidden}");
        }
        assert!(
            draft.contains("putOnClipboard(draftText(card))"),
            "Copy puts the draft's own values on the clipboard"
        );
        let words = function_body(BLOCKS_JS, "draftText");
        for pinned in ["\"To: \"", "\"Cc: \"", "\"Subject: \""] {
            assert!(words.contains(pinned), "the copied draft is missing `{pinned}`");
        }
    }

    /// The composer's keyboard contract, and its two message verbs: Enter sends, Shift+Enter is a
    /// newline, and Copy/Reply are really run by the page — the guard `Tests/test_web_composer.py`
    /// repeats from the outside, kept here so a change to the script fails at the source too.
    #[test]
    fn the_script_sends_on_enter_and_copies_and_quotes_a_message() {
        assert!(JS.contains("event.key === \"Enter\" && !event.shiftKey && !event.isComposing"));
        assert!(JS.contains("composer.requestSubmit()"), "Enter submits the composer form");
        assert!(!JS.contains("event.key === \"Enter\" && event.shiftKey"),
                "Shift+Enter must stay the browser's own newline");
        assert!(JS.contains("if (box.value.trim()) composer.requestSubmit()"),
                "an empty field sends nothing");
        assert!(JS.contains("navigator.clipboard.writeText"), "copy uses the clipboard API");
        assert!(JS.contains("legacyCopy"), "…with the platform command where the page is not secure");
        assert!(JS.contains("document.querySelector('#composer textarea')"),
                "reply puts the quote in the composer");
        assert!(JS.contains("row.getAttribute(\"data-text\")"),
                "copy and reply read the stored words, not the drawn labels");
        assert!(JS.contains("shortCount(used) + \"/\" + shortCount(limit)"),
                "the gauge stays used/window");
    }

    /// Read aloud and dictation are wired only where the browser has the API: the script tests for
    /// the constructors, reveals the server's `hidden` control, and never invents a voice.
    #[test]
    fn the_script_wires_speech_only_when_the_browser_has_it() {
        assert!(JS.contains("window.speechSynthesis"), "read aloud uses the browser's own voice");
        assert!(JS.contains("new SpeechSynthesisUtterance(words)"),
                "it speaks the message's stored words");
        assert!(JS.contains("if (speech && typeof window.SpeechSynthesisUtterance === \"function\")"),
                "the Read control is revealed only where the API exists");
        assert!(JS.contains("reads[i].hidden = false"), "…by clearing the server's `hidden`");
        assert!(JS.contains("window.SpeechRecognition || window.webkitSpeechRecognition"),
                "dictation uses the browser's own recogniser");
        assert!(JS.contains("recognizer.onresult"), "a heard line types into the composer");
        assert!(JS.contains("box.dispatchEvent(new Event(\"input\""),
                "the dictated line grows the field; it never submits it");
        assert!(JS.contains("code.querySelector") || JS.contains("block.querySelector(\"code\")"),
                "a code block copies its own code");
    }

    #[test]
    fn the_script_is_served_as_javascript_and_the_mark_as_svg() {
        assert_eq!(get("app.js").unwrap().1, "text/javascript; charset=utf-8");
        assert_eq!(get("mark.svg").unwrap().1, "image/svg+xml");
        assert!(get("../etc/passwd").is_none());
        assert!(MARK.contains("<svg"));
    }
}
