/* The transcript's cards, drawn in the page.
 *
 * A bot's answer can carry a `::card{…}` line; the server strips it — every kind, exactly as the
 * apps' `CardMarker` does — and leaves an empty
 * `<div class="blocks" data-card="c-9b" data-kind="approval" data-bot="aria">` where it stood. This
 * file fetches that card from `/app/bots/<bot>/cards/<id>` (the same validated JSON
 * `GET /v1/cards/{id}` serves an app) and draws it. Four kinds are drawn here — `blocks`, and the
 * three `card.v1` kinds the Mac and the iPhone draw (`approval`, `task`, `draft-email`), so one
 * message reads the same in all three clients. A marker of a kind this file has no renderer for
 * keeps the server's own "Card not available" line, so the grammar never reaches the reader either.
 *
 * Three rules hold everywhere below:
 *
 * 1. **A bot's string is never parsed as markup.** Every one of them goes through `textContent` on
 *    a node this file created; no HTML is ever assembled from a value. `docs/BLOCKS.md` says every
 *    surface renders text as text, and this is what that means in a browser.
 * 2. **No dependencies and no build step.** One file, ES5-shaped syntax, no imports, no classes.
 * 3. **Numbers are drawn; they are never invented.** A missing series point is a gap in the line,
 *    not a zero, and a formula that does not evaluate becomes a sentence in place of the output.
 *
 * The formula grammar is `docs/BLOCKS.md`'s and nothing else: numbers, ids, `+ - * / ^ ( ) < > ==`,
 * `min max round abs if`, and the eight financial helpers. The host has already refused anything
 * outside it (`cards.rs::check_formula`); this parser is the second half of the same contract, and
 * it tells the reader the name it does not know instead of drawing `NaN`.
 */
"use strict";

(function () {
  // The chart palette is the page's own, not this file's: the eight roles below are read out of the
  // stylesheet's custom properties, so a chart is drawn in whatever theme the page wears — the same
  // roles the apps' block cards use (`Tokens.accent`, `.success`, `.warning`, `.danger`, …). A hex
  // typed here would be a ninth palette, and one that only looked right under Midnight.
  var PALETTE_ROLES = ["accent", "warning", "success", "accent-text", "text-secondary", "danger",
                       "accent-hover", "text-dim"];
  var PALETTE_CACHE = null;

  // One theme role, resolved from the document. The fallback is only reached with the stylesheet
  // missing entirely, where no colour is right.
  function role(name, fallback) {
    var value = getComputedStyle(document.documentElement).getPropertyValue("--db-" + name);
    return (value || "").trim() || fallback;
  }

  function palette() {
    if (!PALETTE_CACHE) {
      PALETTE_CACHE = PALETTE_ROLES.map(function (name) { return role(name, "currentColor"); });
    }
    return PALETTE_CACHE;
  }

  // ---------------------------------------------------------------------------------------------
  // A tiny DOM kit. `el("div", "cls")` and `add(parent, "text")` are the whole of it.
  // ---------------------------------------------------------------------------------------------

  function el(tag, cls) {
    var node = document.createElement(tag);
    if (cls) node.className = cls;
    return node;
  }

  function svgEl(tag, attrs) {
    var node = document.createElementNS("http://www.w3.org/2000/svg", tag);
    if (attrs) {
      for (var key in attrs) {
        if (Object.prototype.hasOwnProperty.call(attrs, key) && attrs[key] !== null && attrs[key] !== undefined) {
          node.setAttribute(key, String(attrs[key]));
        }
      }
    }
    return node;
  }

  function add(parent, text) {
    if (text !== null && text !== undefined && text !== "") parent.appendChild(document.createTextNode(String(text)));
    return parent;
  }

  /** `**bold**` is the only mark: everything else is text, split on the marker and drawn as nodes. */
  function rich(parent, text) {
    var parts = String(text === undefined || text === null ? "" : text).split(/\*\*([^*]+)\*\*/);
    for (var i = 0; i < parts.length; i++) {
      if (!parts[i]) continue;
      if (i % 2 === 1) {
        var strong = el("strong");
        strong.textContent = parts[i];
        parent.appendChild(strong);
      } else {
        parent.appendChild(document.createTextNode(parts[i]));
      }
    }
    return parent;
  }

  function text(value) {
    return value === null || value === undefined ? "" : String(value);
  }

  function isNumber(value) {
    return typeof value === "number" && isFinite(value);
  }

  function group(value) {
    var rounded = Math.round(value * 100) / 100;
    var negative = rounded < 0;
    var parts = String(Math.abs(rounded)).split(".");
    var whole = parts[0];
    var grouped = "";
    for (var i = 0; i < whole.length; i++) {
      if (i > 0 && (whole.length - i) % 3 === 0) grouped += ",";
      grouped += whole[i];
    }
    return (negative ? "-" : "") + grouped + (parts[1] ? "." + parts[1] : "");
  }

  function money(value, unit) {
    if (!isNumber(value)) return text(value);
    return unit ? unit + " " + group(value) : group(value);
  }

  // ---------------------------------------------------------------------------------------------
  // Icons: `docs/BLOCKS.md`'s 30 names, one path each, and a dot for a name this build does not
  // know — never a refusal, because an icon is decoration.
  // ---------------------------------------------------------------------------------------------

  var ICONS = {
    mail: "M3 6h18v12H3z M3 7l9 6 9-6",
    rupee: "M6 6h12 M6 10h12 M14 6c0 4-4 4-8 4l8 8",
    bell: "M6 16V11a6 6 0 0 1 12 0v5l2 3H4z M10 22h4",
    cal: "M4 6h16v15H4z M4 10h16 M8 3v4 M16 3v4",
    check: "M4 12l5 6L20 6",
    clock: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18z M12 7v5l4 2",
    chart: "M4 20V6 M4 20h16 M8 20v-6 M13 20v-9 M18 20V9",
    photo: "M3 5h18v14H3z M8 11a2 2 0 1 0 0-4 2 2 0 0 0 0 4z M21 16l-5-5-8 8",
    spark: "M12 3l2 6 6 2-6 2-2 6-2-6-6-2 6-2z",
    chat: "M4 5h16v11H9l-5 5z",
    brain: "M9 5a4 4 0 0 0-4 4 4 4 0 0 0 1 7 4 4 0 0 0 6 3 4 4 0 0 0 6-3 4 4 0 0 0 1-7 4 4 0 0 0-4-4 4 4 0 0 0-6 0z",
    sun: "M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8z M12 2v2 M12 20v2 M2 12h2 M20 12h2 M5 5l1 1 M18 18l1 1 M19 5l-1 1 M6 18l-1 1",
    moon: "M20 14a8 8 0 0 1-10-10 8 8 0 1 0 10 10z",
    sunset: "M3 18h18 M7 14a5 5 0 0 1 10 0 M12 3v4 M5 8l3 2 M19 8l-3 2 M2 22h20",
    note: "M6 3h9l4 4v14H6z M15 3v4h4 M9 12h7 M9 16h7",
    globe: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18z M3 12h18 M12 3c3 4 3 14 0 18 M12 3c-3 4-3 14 0 18",
    search: "M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14z M16 16l5 5",
    heart: "M12 20s-8-5-8-10a4 4 0 0 1 8-1 4 4 0 0 1 8 1c0 5-8 10-8 10z",
    plane: "M2 13l20-8-6 18-4-7z M12 16l6-11",
    bed: "M3 18V8 M3 12h18v6 M7 12V9h5v3 M16 9h4v3",
    food: "M6 3v8a2 2 0 0 0 4 0V3 M8 11v10 M16 3c-2 2-2 6 0 8v10",
    walk: "M13 5a2 2 0 1 0 0-4 2 2 0 0 0 0 4z M11 8l-3 4 3 2 1 7 M14 8l3 3 2 8",
    pin: "M12 21s7-7 7-12a7 7 0 1 0-14 0c0 5 7 12 7 12z M12 11a2 2 0 1 0 0-4 2 2 0 0 0 0 4z",
    trophy: "M8 4h8v5a4 4 0 0 1-8 0z M8 5H5v2a3 3 0 0 0 3 3 M16 5h3v2a3 3 0 0 1-3 3 M10 17h4l1 4H9z",
    lock: "M6 11h12v10H6z M9 11V7a3 3 0 0 1 6 0v4",
    star: "M12 3l3 6 6 1-4 5 1 6-6-3-6 3 1-6-4-5 6-1z",
    leaf: "M20 4C10 4 4 8 4 15c0 3 2 5 5 5 7 0 11-6 11-16z M6 18L18 6",
    flame: "M12 3c4 5 6 7 6 11a6 6 0 0 1-12 0c0-2 1-3 2-5 1 2 2 2 3 2 0-3-1-5 1-8z",
    ticket: "M3 8h18v3a2 2 0 0 0 0 4v3H3v-3a2 2 0 0 0 0-4z M9 8v10",
    info: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18z M12 11v6 M12 8v.5",
    alert: "M12 3l9 17H3z M12 9v5 M12 17v.5"
  };

  function icon(name, cls) {
    var node = svgEl("svg", {
      class: "blk-icon" + (cls ? " " + cls : ""),
      viewBox: "0 0 24 24",
      width: 16,
      height: 16,
      fill: "none",
      stroke: "currentColor",
      "stroke-width": 1.7,
      "stroke-linecap": "round",
      "stroke-linejoin": "round",
      "aria-hidden": "true"
    });
    if (ICONS[name]) {
      node.appendChild(svgEl("path", { d: ICONS[name] }));
    } else {
      // An unknown icon is a dot: decoration never breaks a card.
      node.appendChild(svgEl("circle", { cx: 12, cy: 12, r: 3, fill: "currentColor", stroke: "none" }));
    }
    return node;
  }

  // ---------------------------------------------------------------------------------------------
  // The formula grammar. Same surface as `duned/src/cards.rs::check_formula`; this half evaluates.
  // ---------------------------------------------------------------------------------------------

  var FUNCTIONS = {
    min: function () { return Math.min.apply(null, arguments); },
    max: function () { return Math.max.apply(null, arguments); },
    round: function (value, places) {
      var factor = Math.pow(10, places || 0);
      return Math.round(value * factor) / factor;
    },
    abs: function (value) { return Math.abs(value); },
    if: function (condition, whenTrue, whenFalse) { return condition ? whenTrue : whenFalse; },
    emi: function (principal, rate, years) { return emi(principal, rate, years); },
    sip: function (monthly, rate, years) { return sipValue(monthly, rate, years); },
    pct: function (part, whole) { return whole === 0 ? 0 : (part / whole) * 100; },
    prepay_years: function (principal, rate, years, extra) {
      return years - prepayMonths(principal, rate, years, extra) / 12;
    },
    prepay_interest: function (principal, rate, years, extra) {
      var months = prepayMonths(principal, rate, years, extra);
      var paid = months * (emi(principal, rate, years) + extra);
      return Math.max(0, totalInterest(principal, rate, years) - (paid - principal));
    },
    balance: function (principal, rate, years, after) { return balanceAfter(principal, rate, years, after); },
    principal_paid: function (principal, rate, years, after) {
      return principal - balanceAfter(principal, rate, years, after);
    },
    interest_paid: function (principal, rate, years, after) {
      var months = Math.min(Math.round(after * 12), Math.round(years * 12));
      return Math.max(0, months * emi(principal, rate, years) - (principal - balanceAfter(principal, rate, years, after)));
    },
    sip_value: function (monthly, rate, after) { return sipValue(monthly, rate, after); }
  };

  /** The monthly payment on `principal` at `rate` percent a year over `years`. */
  function emi(principal, rate, years) {
    var monthly = rate / 1200;
    var count = Math.round(years * 12);
    if (count <= 0) return 0;
    if (monthly === 0) return principal / count;
    var growth = Math.pow(1 + monthly, count);
    return (principal * monthly * growth) / (growth - 1);
  }

  function totalInterest(principal, rate, years) {
    return Math.max(0, emi(principal, rate, years) * Math.round(years * 12) - principal);
  }

  function balanceAfter(principal, rate, years, after) {
    var monthly = rate / 1200;
    var paid = Math.min(Math.round(after * 12), Math.round(years * 12));
    var payment = emi(principal, rate, years);
    if (monthly === 0) return Math.max(0, principal - payment * paid);
    var growth = Math.pow(1 + monthly, paid);
    return Math.max(0, principal * growth - (payment * (growth - 1)) / monthly);
  }

  /** A monthly investment of `monthly` at `rate` percent a year, for `years`. */
  function sipValue(monthly, rate, years) {
    var month = rate / 1200;
    var count = Math.round(years * 12);
    if (count <= 0) return 0;
    if (month === 0) return monthly * count;
    var growth = Math.pow(1 + month, count);
    return monthly * ((growth - 1) / month) * (1 + month);
  }

  /** How many months a payment of `emi + extra` takes to clear `principal`. */
  function prepayMonths(principal, rate, years, extra) {
    var month = rate / 1200;
    var payment = emi(principal, rate, years) + extra;
    var balance = principal;
    var months = 0;
    var ceiling = Math.round(years * 12) + 1;
    while (balance > 0.005 && months < ceiling) {
      balance = balance * (1 + month) - payment;
      months++;
    }
    return months;
  }

  function tokenizeFormula(source) {
    var out = [];
    var index = 0;
    var src = String(source);
    while (index < src.length) {
      var ch = src.charAt(index);
      if (/\s/.test(ch)) { index++; continue; }
      if (/[0-9.]/.test(ch)) {
        var start = index;
        while (index < src.length && /[0-9.]/.test(src.charAt(index))) index++;
        if (index < src.length && /[eE]/.test(src.charAt(index))) {
          index++;
          if (index < src.length && /[+-]/.test(src.charAt(index))) index++;
          while (index < src.length && /[0-9]/.test(src.charAt(index))) index++;
        }
        var number = Number(src.slice(start, index));
        if (!isFinite(number)) throw new Error("`" + src.slice(start, index) + "` is not a finite number");
        out.push({ t: "num", v: number });
        continue;
      }
      if (/[A-Za-z_]/.test(ch)) {
        var head = index;
        while (index < src.length && /[A-Za-z0-9_.]/.test(src.charAt(index))) index++;
        out.push({ t: "name", v: src.slice(head, index) });
        continue;
      }
      if (ch === "=") {
        if (src.charAt(index + 1) === "=") { out.push({ t: "sym", v: "==" }); index += 2; continue; }
        throw new Error("`=` at " + index + " compares nothing; write `==`");
      }
      if ("+-*/^(),<>".indexOf(ch) >= 0) { out.push({ t: "sym", v: ch }); index++; continue; }
      throw new Error("`" + ch + "` at " + index + " is not part of a formula");
    }
    return out;
  }

  function parseFormula(source) {
    var tokens = tokenizeFormula(source);
    var at = 0;

    function peek() { return at < tokens.length ? tokens[at] : null; }
    function eat(symbol) {
      var token = peek();
      if (token && token.t === "sym" && token.v === symbol) { at++; return true; }
      return false;
    }

    function expression() {
      var node = sum();
      for (var i = 0; i < 3; i++) {
        var symbol = ["<", ">", "=="][i];
        if (eat(symbol)) node = { k: "op", op: symbol, a: node, b: sum() };
      }
      return node;
    }
    function sum() {
      var node = product();
      while (true) {
        if (eat("+")) node = { k: "op", op: "+", a: node, b: product() };
        else if (eat("-")) node = { k: "op", op: "-", a: node, b: product() };
        else return node;
      }
    }
    function product() {
      var node = unary();
      while (true) {
        if (eat("*")) node = { k: "op", op: "*", a: node, b: unary() };
        else if (eat("/")) node = { k: "op", op: "/", a: node, b: unary() };
        else return node;
      }
    }
    function unary() {
      if (eat("-")) return { k: "neg", a: unary() };
      return power();
    }
    function power() {
      var node = primary();
      if (eat("^")) return { k: "op", op: "^", a: node, b: unary() };
      return node;
    }
    function primary() {
      var token = peek();
      if (!token) throw new Error("it ends where a value was expected");
      if (token.t === "num") { at++; return { k: "num", v: token.v }; }
      if (token.t === "sym" && token.v === "(") {
        at++;
        var inner = expression();
        if (!eat(")")) throw new Error("a `(` is never closed");
        return inner;
      }
      if (token.t === "name") {
        at++;
        if (!eat("(")) return { k: "name", v: token.v };
        var args = [];
        if (!eat(")")) {
          while (true) {
            args.push(expression());
            if (eat(",")) continue;
            if (eat(")")) break;
            throw new Error("`" + token.v + "(` is never closed");
          }
        }
        if (!FUNCTIONS[token.v]) throw new Error("calls `" + token.v + "`, which this page does not know");
        return { k: "call", name: token.v, args: args };
      }
      throw new Error("`" + token.v + "` is not a value");
    }

    var ast = expression();
    if (at !== tokens.length) throw new Error("there is more after the end of it");
    return ast;
  }

  function evaluateNode(node, scope) {
    if (node.k === "num") return node.v;
    if (node.k === "name") {
      if (!Object.prototype.hasOwnProperty.call(scope, node.v)) {
        throw new Error("names `" + node.v + "`, which this card does not define");
      }
      var bound = scope[node.v];
      if (!isNumber(bound)) throw new Error("names `" + node.v + "`, which is not a number");
      return bound;
    }
    if (node.k === "neg") return -evaluateNode(node.a, scope);
    if (node.k === "call") {
      var values = node.args.map(function (arg) { return evaluateNode(arg, scope); });
      return FUNCTIONS[node.name].apply(null, values);
    }
    var left = evaluateNode(node.a, scope);
    var right = evaluateNode(node.b, scope);
    switch (node.op) {
      case "+": return left + right;
      case "-": return left - right;
      case "*": return left * right;
      case "/": return right === 0 ? 0 : left / right;
      case "^": return Math.pow(left, right);
      case "<": return left < right ? 1 : 0;
      case ">": return left > right ? 1 : 0;
      case "==": return left === right ? 1 : 0;
      default: throw new Error("`" + node.op + "` is not part of a formula");
    }
  }

  /** `{value}` or `{error}` — never `NaN` on a card. */
  function evaluate(source, scope) {
    try {
      var value = evaluateNode(parseFormula(source), scope || {});
      if (!isFinite(value)) return { error: "this formula does not produce a finite number" };
      return { value: value };
    } catch (error) {
      return { error: error.message };
    }
  }

  // ---------------------------------------------------------------------------------------------
  // Charts. One SVG per chart, with a y scale, x labels, a legend, and a shape per `kind`.
  // ---------------------------------------------------------------------------------------------

  function drawChart(spec) {
    var box = el("figure", "blk-chart");
    if (spec.title) {
      var caption = el("figcaption");
      add(caption, spec.title);
      box.appendChild(caption);
    }
    var kind = spec.kind || "bar";
    var series = (spec.series || []).filter(function (one) { return one && Array.isArray(one.data); });
    var labels = Array.isArray(spec.x) ? spec.x : [];
    var count = Math.max(labels.length, series.length ? Math.max.apply(null, series.map(function (s) { return s.data.length; })) : 0);
    if (!series.length || count === 0) {
      box.appendChild(note("This chart has no data to draw."));
      return box;
    }

    var width = 640;
    var height = 260;
    var left = 52;
    var right = 12;
    var top = 14;
    var bottom = 34;
    var plotWidth = width - left - right;
    var plotHeight = height - top - bottom;

    var stacked = kind === "stacked";
    var totals = [];
    for (var i = 0; i < count; i++) {
      var total = 0;
      for (var s = 0; s < series.length; s++) {
        var point = series[s].data[i];
        if (isNumber(point)) total += Math.max(0, point);
      }
      totals.push(total);
    }
    var peak = 0;
    for (var p = 0; p < count; p++) {
      var value = stacked ? totals[p] : 0;
      if (!stacked) {
        for (var t = 0; t < series.length; t++) {
          var candidate = series[t].data[p];
          if (isNumber(candidate)) value = Math.max(value, Math.abs(candidate));
        }
      }
      peak = Math.max(peak, value);
    }
    if (peak <= 0) peak = 1;
    peak = niceCeil(peak);

    var svg = svgEl("svg", {
      class: "blk-chart-svg",
      viewBox: "0 0 " + width + " " + height,
      role: "img",
      "aria-label": spec.title ? "chart: " + spec.title : "chart"
    });

    // The y axis: four ticks, a hairline each, and the value printed in the block's unit.
    for (var tick = 0; tick <= 4; tick++) {
      var yValue = (peak / 4) * tick;
      var y = top + plotHeight - (yValue / peak) * plotHeight;
      svg.appendChild(svgEl("line", { x1: left, x2: width - right, y1: y, y2: y, class: "blk-axis-line" }));
      var label = svgEl("text", { x: left - 8, y: y + 3.5, class: "blk-axis-label", "text-anchor": "end" });
      add(label, group(yValue));
      svg.appendChild(label);
    }

    // The x labels: every one when they fit, every other when they do not.
    var step = count > 8 ? Math.ceil(count / 8) : 1;
    for (var x = 0; x < count; x += step) {
      var at = left + (count === 1 ? plotWidth / 2 : (x + 0.5) * (plotWidth / count));
      var xLabel = svgEl("text", {
        x: at,
        y: height - 12,
        class: "blk-axis-label",
        "text-anchor": "middle"
      });
      add(xLabel, labels[x] === undefined ? String(x + 1) : text(labels[x]));
      svg.appendChild(xLabel);
    }

    function xAt(index) {
      return left + (index + 0.5) * (plotWidth / count);
    }
    function yAt(value) {
      return top + plotHeight - (value / peak) * plotHeight;
    }

    if (kind === "donut" || kind === "pie") {
      svg.remove();
      box.appendChild(pieChart(series, labels, kind === "donut"));
      box.appendChild(legend(series));
      return box;
    }

    var slot = plotWidth / count;
    if (kind === "hbar") {
      svg.remove();
      box.appendChild(barChartHorizontal(series, labels, peak));
      box.appendChild(legend(series));
      return box;
    }

    if (kind === "bar" || kind === "stacked") {
      var barWidth = stacked ? slot * 0.6 : (slot * 0.7) / series.length;
      for (var row = 0; row < count; row++) {
        var base = 0;
        for (var seriesIndex = 0; seriesIndex < series.length; seriesIndex++) {
          var pointValue = series[seriesIndex].data[row];
          if (!isNumber(pointValue)) continue;
          if (stacked) {
            var yTop = yAt(base + Math.max(0, pointValue));
            var yBottom = yAt(base);
            base += Math.max(0, pointValue);
            var rect = svgEl("rect", {
              x: xAt(row) - slot * 0.3,
              y: yTop,
              width: slot * 0.6,
              height: Math.max(0.5, yBottom - yTop),
              fill: palette()[seriesIndex % palette().length],
              class: "blk-bar"
            });
            svg.appendChild(rect);
          } else {
            var zero = yAt(0);
            var barTop = yAt(Math.max(0, pointValue));
            var offset = xAt(row) - (barWidth * series.length) / 2;
            var bar = svgEl("rect", {
              x: offset + seriesIndex * barWidth,
              y: barTop,
              width: Math.max(1, barWidth - 1.5),
              height: Math.max(0.5, zero - barTop),
              fill: palette()[seriesIndex % palette().length],
              class: "blk-bar",
              rx: 2
            });
            svg.appendChild(bar);
          }
        }
      }
    } else {
      // line, area, combo: a path per series, and bars first for combo.
      if (kind === "combo") {
        var comboWidth = (slot * 0.45) / 1;
        var first = series[0];
        for (var c = 0; c < count; c++) {
          var comboPoint = first.data[c];
          if (!isNumber(comboPoint)) continue;
          svg.appendChild(svgEl("rect", {
            x: xAt(c) - comboWidth / 2,
            y: yAt(Math.max(0, comboPoint)),
            width: comboWidth,
            height: Math.max(0.5, yAt(0) - yAt(Math.max(0, comboPoint))),
            fill: palette()[0],
            class: "blk-bar",
            rx: 2
          }));
        }
      }
      for (var line = kind === "combo" ? 1 : 0; line < series.length; line++) {
        var path = "";
        var area = "";
        var started = false;
        for (var index = 0; index < count; index++) {
          var reading = series[line].data[index];
          if (!isNumber(reading)) {
            // A gap is a gap: the line breaks rather than dropping to zero.
            started = false;
            continue;
          }
          var xPosition = xAt(index);
          var yPosition = yAt(reading);
          path += (started ? "L" : "M") + xPosition.toFixed(1) + " " + yPosition.toFixed(1) + " ";
          if (kind === "area" && !started) area += "M" + xPosition.toFixed(1) + " " + yAt(0).toFixed(1) + " ";
          if (kind === "area") area += "L" + xPosition.toFixed(1) + " " + yPosition.toFixed(1) + " ";
          started = true;
        }
        if (kind === "area") {
          var lastX = left + plotWidth;
          svg.appendChild(svgEl("path", {
            d: area + "L" + lastX.toFixed(1) + " " + yAt(0).toFixed(1) + " Z",
            fill: palette()[line % palette().length],
            "fill-opacity": 0.22,
            stroke: "none"
          }));
        }
        if (path) {
          svg.appendChild(svgEl("path", {
            d: path,
            fill: "none",
            stroke: palette()[line % palette().length],
            "stroke-width": 2,
            "stroke-linejoin": "round",
            "stroke-linecap": "round"
          }));
        }
        if (count <= 24 && kind !== "area") {
          for (var dot = 0; dot < count; dot++) {
            var dotValue = series[line].data[dot];
            if (!isNumber(dotValue)) continue;
            svg.appendChild(svgEl("circle", {
              cx: xAt(dot),
              cy: yAt(dotValue),
              r: 2.4,
              fill: palette()[line % palette().length]
            }));
          }
        }
      }
    }

    box.appendChild(svg);
    box.appendChild(legend(series));
    if (spec.unit) {
      var unit = el("p", "blk-meta");
      add(unit, "in " + spec.unit);
      box.appendChild(unit);
    }
    return box;
  }

  function niceCeil(value) {
    var power = Math.pow(10, Math.floor(Math.log(value) / Math.LN10));
    var scaled = value / power;
    var step = scaled <= 1 ? 1 : scaled <= 2 ? 2 : scaled <= 5 ? 5 : 10;
    return step * power;
  }

  function legend(series) {
    var row = el("div", "blk-legend");
    for (var i = 0; i < series.length; i++) {
      var item = el("span", "blk-legend-item");
      var swatch = el("span", "blk-swatch");
      swatch.style.background = palette()[i % palette().length];
      item.appendChild(swatch);
      add(item, text(series[i].name));
      row.appendChild(item);
    }
    return row;
  }

  function pieChart(series, labels, donut) {
    var data = series[0].data || [];
    var values = data.map(function (value) { return isNumber(value) ? Math.max(0, value) : 0; });
    var total = values.reduce(function (sum, value) { return sum + value; }, 0);
    var svg = svgEl("svg", { class: "blk-chart-svg blk-pie", viewBox: "0 0 260 260", role: "img", "aria-label": "pie chart" });
    if (total <= 0) {
      svg.appendChild(svgEl("circle", { cx: 130, cy: 130, r: 90, class: "blk-axis-line" }));
      return svg;
    }
    var start = -Math.PI / 2;
    for (var i = 0; i < values.length; i++) {
      if (values[i] <= 0) continue;
      var sweep = (values[i] / total) * Math.PI * 2;
      var end = start + sweep;
      var large = sweep > Math.PI ? 1 : 0;
      var path = "M130 130 L" + (130 + 100 * Math.cos(start)).toFixed(2) + " " + (130 + 100 * Math.sin(start)).toFixed(2) +
        " A100 100 0 " + large + " 1 " + (130 + 100 * Math.cos(end)).toFixed(2) + " " + (130 + 100 * Math.sin(end)).toFixed(2) + " Z";
      svg.appendChild(svgEl("path", { d: path, fill: palette()[i % palette().length], stroke: role("canvas", "none"), "stroke-width": 1 }));
      start = end;
    }
    if (donut) {
      svg.appendChild(svgEl("circle", { cx: 130, cy: 130, r: 58, fill: role("canvas", "none") }));
      var centre = svgEl("text", { x: 130, y: 136, class: "blk-axis-label", "text-anchor": "middle" });
      add(centre, group(total));
      svg.appendChild(centre);
    }
    return svg;
  }

  function barChartHorizontal(series, labels, peak) {
    var rows = Math.max(labels.length, series[0].data.length);
    var width = 640;
    var rowHeight = 26;
    var height = rows * rowHeight + 10;
    var labelWidth = 120;
    var svg = svgEl("svg", { class: "blk-chart-svg", viewBox: "0 0 " + width + " " + height, role: "img", "aria-label": "bar chart" });
    for (var i = 0; i < rows; i++) {
      var value = series[0].data[i];
      if (!isNumber(value)) continue;
      var y = 6 + i * rowHeight;
      var name = labels[i] === undefined ? String(i + 1) : text(labels[i]);
      var label = svgEl("text", { x: labelWidth - 8, y: y + 15, class: "blk-axis-label", "text-anchor": "end" });
      add(label, name);
      svg.appendChild(label);
      var barWidth = Math.max(1, (Math.abs(value) / peak) * (width - labelWidth - 60));
      svg.appendChild(svgEl("rect", {
        x: labelWidth,
        y: y + 4,
        width: barWidth,
        height: rowHeight - 10,
        fill: palette()[i % palette().length],
        rx: 3,
        class: "blk-bar"
      }));
      var printed = svgEl("text", { x: labelWidth + barWidth + 6, y: y + 15, class: "blk-axis-label" });
      add(printed, group(value));
      svg.appendChild(printed);
    }
    return svg;
  }

  function note(sentence) {
    var line = el("p", "blk-meta");
    add(line, sentence);
    return line;
  }

  // ---------------------------------------------------------------------------------------------
  // Sending. A press sends through the composer the page already has — the same form, the same
  // route, the same CSRF token — so an interactive block cannot invent a second write path.
  // ---------------------------------------------------------------------------------------------

  function composerBox() {
    var form = document.getElementById("composer");
    if (!form) return null;
    return { form: form, box: form.querySelector('textarea[name="text"]') };
  }

  function sendMessage(value) {
    var found = composerBox();
    if (!found || !found.box) return false;
    found.box.value = value;
    found.box.dispatchEvent(new Event("input", { bubbles: true }));
    if (typeof found.form.requestSubmit === "function") found.form.requestSubmit();
    else found.form.submit();
    return true;
  }

  function fillComposer(value) {
    var found = composerBox();
    if (!found || !found.box) return false;
    found.box.value = value;
    found.box.dispatchEvent(new Event("input", { bubbles: true }));
    found.box.focus();
    return true;
  }

  function actionButton(label, run, cls) {
    var button = el("button", cls || "blk-button");
    button.type = "button";
    add(button, label);
    button.addEventListener("click", function () {
      if (!sendMessage(run)) {
        button.disabled = true;
        add(button, " — this page has nothing to send with");
      }
    });
    return button;
  }

  // ---------------------------------------------------------------------------------------------
  // One function per block type. `RENDER` is the table the guard reads: every type in
  // `docs/BLOCKS.md` is a key here, and an unknown type is a sentence rather than a blank space.
  // ---------------------------------------------------------------------------------------------

  function drawSection(spec) {
    var wrapper = el("section", "blk-section");
    if (spec.title) {
      var head = spec.collapsed ? el("details", "blk-fold") : el("div", "blk-section-body");
      if (spec.collapsed) {
        var summary = el("summary");
        add(summary, spec.title);
        head.appendChild(summary);
        var inner = el("div", "blk-children");
        drawInto(inner, spec.children);
        head.appendChild(inner);
        wrapper.appendChild(head);
        return wrapper;
      }
      var title = el("h4");
      add(title, spec.title);
      wrapper.appendChild(title);
      drawInto(head, spec.children);
      wrapper.appendChild(head);
      return wrapper;
    }
    drawInto(wrapper, spec.children);
    return wrapper;
  }

  function childrenBlock(spec, cls) {
    var holder = el("div", cls);
    drawInto(holder, spec.children);
    return holder;
  }

  function drawTabs(spec) {
    var holder = el("div", "blk-tabs");
    var tabs = spec.tabs || [];
    if (!tabs.length) return holder;
    var strip = el("div", "blk-tab-strip");
    var panel = el("div", "blk-tab-panel");
    var buttons = [];
    tabs.forEach(function (tab, index) {
      var button = el("button", "blk-tab" + (index === 0 ? " active" : ""));
      button.type = "button";
      add(button, text(tab.label));
      button.addEventListener("click", function () {
        buttons.forEach(function (other) { other.classList.remove("active"); });
        button.classList.add("active");
        panel.textContent = "";
        drawInto(panel, tab.children);
      });
      buttons.push(button);
      strip.appendChild(button);
    });
    holder.appendChild(strip);
    drawInto(panel, tabs[0].children);
    holder.appendChild(panel);
    return holder;
  }

  function drawInclude(spec) {
    var box = el("div", "blk-include");
    add(box, "A tool board (" + text(spec.id) + "). This page does not draw boards — the apps do.");
    return box;
  }

  function drawKpis(spec) {
    var grid = el("div", "blk-kpis");
    (spec.items || []).forEach(function (item) {
      var card = el("div", "blk-kpi");
      var label = el("p", "blk-kpi-label");
      add(label, text(item.label));
      card.appendChild(label);
      var value = el("p", "blk-kpi-value");
      add(value, isNumber(item.value) ? group(item.value) : text(item.value));
      if (item.unit) {
        var unit = el("span", "blk-unit");
        add(unit, item.unit);
        value.appendChild(unit);
      }
      card.appendChild(value);
      if (isNumber(item.change)) {
        var change = el("span", "blk-change" + (item.change < 0 ? " down" : " up"));
        add(change, (item.change > 0 ? "+" : "") + group(item.change) + (item.change_unit || ""));
        card.appendChild(change);
      }
      if (Array.isArray(item.trend) && item.trend.length > 1) {
        card.appendChild(sparkline(item.trend));
      }
      grid.appendChild(card);
    });
    return grid;
  }

  function sparkline(values) {
    var width = 90;
    var height = 22;
    var numbers = values.filter(isNumber);
    var svg = svgEl("svg", { class: "blk-spark", viewBox: "0 0 " + width + " " + height, "aria-hidden": "true" });
    if (numbers.length < 2) return svg;
    var low = Math.min.apply(null, numbers);
    var high = Math.max.apply(null, numbers);
    var span = high - low || 1;
    var path = "";
    for (var i = 0; i < numbers.length; i++) {
      var x = (i / (numbers.length - 1)) * (width - 2) + 1;
      var y = height - 1 - ((numbers[i] - low) / span) * (height - 2);
      path += (i === 0 ? "M" : "L") + x.toFixed(1) + " " + y.toFixed(1) + " ";
    }
    svg.appendChild(svgEl("path", { d: path, fill: "none", stroke: role("accent", "currentColor"), "stroke-width": 1.6, "stroke-linecap": "round" }));
    return svg;
  }

  function drawTable(spec) {
    var figure = el("figure", "blk-table");
    var table = el("table");
    var head = el("thead");
    var headRow = el("tr");
    (spec.columns || []).forEach(function (column) {
      var cell = el("th");
      add(cell, text(column));
      headRow.appendChild(cell);
    });
    head.appendChild(headRow);
    table.appendChild(head);
    var body = el("tbody");
    var highlight = spec.highlight || null;
    (spec.rows || []).forEach(function (row, rowIndex) {
      var tr = el("tr");
      if (highlight && highlight.row === rowIndex) tr.className = "good";
      (row || []).forEach(function (value, columnIndex) {
        var cell = el("td");
        if (highlight && highlight.column === columnIndex) cell.className = "good";
        add(cell, isNumber(value) ? group(value) : text(value));
        tr.appendChild(cell);
      });
      body.appendChild(tr);
    });
    table.appendChild(body);
    figure.appendChild(table);
    if (spec.caption) {
      var caption = el("figcaption");
      add(caption, spec.caption);
      figure.appendChild(caption);
    }
    return figure;
  }

  function drawList(spec) {
    var box = el("div", "blk-list");
    if (spec.title) {
      var title = el("p", "blk-title");
      add(title, spec.title);
      box.appendChild(title);
    }
    (spec.items || []).forEach(function (item, index) {
      var row = el("div", "blk-row");
      if (spec.ranked) {
        var rank = el("span", "blk-rank");
        add(rank, String(index + 1));
        row.appendChild(rank);
      } else if (item.icon) {
        row.appendChild(icon(item.icon));
      } else if (item.image) {
        var thumb = el("img", "blk-thumb");
        thumb.src = item.image;
        thumb.alt = "";
        thumb.loading = "lazy";
        thumb.referrerPolicy = "no-referrer";
        row.appendChild(thumb);
      }
      var body = el("div", "blk-row-body");
      var name = el("p", "blk-row-title");
      add(name, text(item.title));
      body.appendChild(name);
      if (item.subtitle) {
        var subtitle = el("p", "blk-meta");
        add(subtitle, item.subtitle);
        body.appendChild(subtitle);
      }
      row.appendChild(body);
      if (item.value !== undefined) {
        var value = el("span", "blk-row-value");
        add(value, isNumber(item.value) ? group(item.value) : text(item.value));
        row.appendChild(value);
      }
      if (item.run) row.appendChild(actionButton("Send", item.run, "blk-link-button"));
      if (item.url) row.appendChild(anchor("Open", item.url));
      box.appendChild(row);
    });
    return box;
  }

  function anchor(label, url) {
    var link = el("a", "blk-link");
    link.href = url;
    link.rel = "noopener noreferrer";
    link.target = "_blank";
    add(link, label);
    return link;
  }

  function drawHeatmap(spec) {
    var figure = el("figure", "blk-heatmap");
    if (spec.title) {
      var caption = el("figcaption");
      add(caption, spec.title);
      figure.appendChild(caption);
    }
    var values = spec.values || [];
    var flat = [];
    values.forEach(function (row) { (row || []).forEach(function (value) { if (isNumber(value)) flat.push(value); }); });
    var low = flat.length ? Math.min.apply(null, flat) : 0;
    var high = flat.length ? Math.max.apply(null, flat) : 1;
    var span = high - low || 1;
    var table = el("table", "blk-heat");
    var head = el("tr");
    head.appendChild(el("th"));
    (spec.cols || []).forEach(function (column) {
      var cell = el("th");
      add(cell, text(column));
      head.appendChild(cell);
    });
    table.appendChild(head);
    (spec.rows || []).forEach(function (rowLabel, rowIndex) {
      var tr = el("tr");
      var th = el("th");
      add(th, text(rowLabel));
      tr.appendChild(th);
      (values[rowIndex] || []).forEach(function (value) {
        var cell = el("td");
        if (isNumber(value)) {
          var share = (value - low) / span;
          cell.style.background = "rgba(224, 122, 63, " + (0.12 + share * 0.68).toFixed(3) + ")";
          add(cell, group(value) + (spec.unit || ""));
        }
        tr.appendChild(cell);
      });
      table.appendChild(tr);
    });
    figure.appendChild(table);
    return figure;
  }

  function drawProgress(spec) {
    var box = el("div", "blk-progress");
    if (spec.title) {
      var title = el("p", "blk-title");
      add(title, spec.title);
      box.appendChild(title);
    }
    var share = spec.goal > 0 ? Math.max(0, Math.min(1, spec.value / spec.goal)) : 0;
    var track = el("div", "blk-track");
    var fill = el("div", "blk-fill");
    fill.style.width = (share * 100).toFixed(1) + "%";
    track.appendChild(fill);
    box.appendChild(track);
    var line = el("p", "blk-meta");
    add(line, group(spec.value) + " of " + group(spec.goal) + (spec.unit ? " " + spec.unit : ""));
    box.appendChild(line);
    (spec.steps || []).forEach(function (step) {
      var chip = el("span", "blk-step" + (isNumber(step.at) && spec.value >= step.at ? " done" : ""));
      add(chip, text(step.label));
      box.appendChild(chip);
    });
    return box;
  }

  function drawStreak(spec) {
    var box = el("div", "blk-streak");
    var count = el("p", "blk-kpi-value");
    add(count, group(spec.count));
    box.appendChild(count);
    var label = el("p", "blk-meta");
    add(label, text(spec.label || "Current streak") + (spec.unit ? " · " + spec.unit : ""));
    box.appendChild(label);
    var week = el("div", "blk-week");
    (spec.days || []).forEach(function (day) {
      var slot = el("span", "blk-day" + (day.done ? " done" : "") + (day.today ? " today" : ""));
      add(slot, text(day.label || (day.date || "").slice(-2)));
      week.appendChild(slot);
    });
    if (week.childNodes.length) box.appendChild(week);
    return box;
  }

  function drawTimeline(spec) {
    var box = el("div", "blk-timeline");
    if (spec.title) {
      var title = el("p", "blk-title");
      add(title, spec.title);
      box.appendChild(title);
    }
    (spec.groups || []).forEach(function (group) {
      var heading = el("p", "blk-group");
      add(heading, text(group.label));
      box.appendChild(heading);
      (group.items || []).forEach(function (item) {
        var row = el("div", "blk-event");
        if (item.icon) row.appendChild(icon(item.icon));
        var body = el("div", "blk-row-body");
        var head = el("p", "blk-row-title");
        if (item.time) {
          var when = el("span", "blk-time");
          add(when, item.time + " · ");
          head.appendChild(when);
        }
        add(head, text(item.title));
        body.appendChild(head);
        if (item.place) {
          var place = el("p", "blk-meta");
          add(place, item.place);
          body.appendChild(place);
        }
        if (item.note) {
          var noteLine = el("p", "blk-meta");
          add(noteLine, item.note);
          body.appendChild(noteLine);
        }
        row.appendChild(body);
        box.appendChild(row);
      });
    });
    return box;
  }

  function drawFlow(spec) {
    var box = el("div", "blk-flow " + (spec.direction === "down" ? "down" : "right"));
    if (spec.title) {
      var title = el("p", "blk-title");
      add(title, spec.title);
      box.appendChild(title);
    }
    var rail = el("div", "blk-nodes");
    (spec.nodes || []).forEach(function (node, index) {
      var cell = el("div", "blk-node");
      var head = el("p", "blk-node-label");
      if (node.icon) head.appendChild(icon(node.icon));
      add(head, text(node.label));
      cell.appendChild(head);
      if (Array.isArray(node.holds) && node.holds.length) {
        cell.appendChild(chipsOf(node.holds));
      }
      if (node.note) {
        var noteLine = el("p", "blk-meta");
        add(noteLine, node.note);
        cell.appendChild(noteLine);
      }
      rail.appendChild(cell);
      if (index < spec.nodes.length - 1) {
        var arrow = el("span", "blk-arrow");
        add(arrow, spec.direction === "down" ? "↓" : "→");
        rail.appendChild(arrow);
      }
    });
    box.appendChild(rail);
    (spec.groups || []).forEach(function (group) {
      var chip = el("span", "blk-step");
      add(chip, text(group.label) + (isNumber(group.count) ? " ×" + group.count : ""));
      box.appendChild(chip);
    });
    return box;
  }

  function drawSteps(spec) {
    var box = el("div", "blk-steps");
    if (spec.title) {
      var title = el("p", "blk-title");
      add(title, spec.title);
      box.appendChild(title);
    }
    (spec.items || []).forEach(function (step, index) {
      var row = el("div", "blk-step-row");
      var badge = el("span", "blk-rank");
      add(badge, String(index + 1));
      row.appendChild(badge);
      var body = el("div", "blk-row-body");
      var head = el("p", "blk-row-title");
      add(head, text(step.title));
      if (step.node) {
        var node = el("span", "blk-meta");
        add(node, " · lights " + step.node);
        head.appendChild(node);
      }
      body.appendChild(head);
      if (step.text) {
        var line = el("p");
        rich(line, step.text);
        body.appendChild(line);
      }
      if (Array.isArray(step.holds)) {
        body.appendChild(chipsOf(step.holds));
      } else if (step.holds && typeof step.holds === "object") {
        for (var node in step.holds) {
          if (!Object.prototype.hasOwnProperty.call(step.holds, node)) continue;
          var label = el("p", "blk-meta");
          add(label, node + ":");
          body.appendChild(label);
          body.appendChild(chipsOf(step.holds[node]));
        }
      }
      row.appendChild(body);
      box.appendChild(row);
    });
    if (spec["for"]) {
      var follows = el("p", "blk-meta");
      add(follows, "follows the flow " + spec["for"]);
      box.appendChild(follows);
    }
    return box;
  }

  function drawLayers(spec) {
    var box = el("div", "blk-layers");
    if (spec.title) {
      var title = el("p", "blk-title");
      add(title, spec.title);
      box.appendChild(title);
    }
    (spec.layers || []).forEach(function (layer) {
      var slab = el("div", "blk-layer " + text(layer.tone || "grey"));
      var head = el("p", "blk-row-title");
      add(head, text(layer.label));
      slab.appendChild(head);
      if (layer.note) {
        var noteLine = el("p", "blk-meta");
        add(noteLine, layer.note);
        slab.appendChild(noteLine);
      }
      box.appendChild(slab);
    });
    if (spec.caption) box.appendChild(note(spec.caption));
    return box;
  }

  function drawFlip(spec) {
    var box = el("div", "blk-flips");
    if (spec.title) {
      var title = el("p", "blk-title");
      add(title, spec.title);
      box.appendChild(title);
    }
    (spec.cards || []).forEach(function (card) {
      var button = el("button", "blk-flip");
      button.type = "button";
      var showing = el("span", "blk-flip-front");
      add(showing, text(card.front));
      button.appendChild(showing);
      var flipped = false;
      button.addEventListener("click", function () {
        flipped = !flipped;
        button.textContent = "";
        add(button, flipped ? text(card.back) : text(card.front));
        button.className = "blk-flip" + (flipped ? " back" : "");
      });
      box.appendChild(button);
    });
    return box;
  }

  function drawChecklist(spec) {
    var box = el("div", "blk-checklist");
    if (spec.title) {
      var title = el("p", "blk-title");
      add(title, spec.title);
      box.appendChild(title);
    }
    var list = el("ol");
    if (!spec.numbered) list.className = "plain";
    (spec.items || []).forEach(function (entry, index) {
      var item = el("li");
      var label = el("label");
      var box_ = el("input");
      box_.type = "checkbox";
      box_.id = "blk-check-" + index + "-" + Math.random().toString(36).slice(2, 8);
      label.appendChild(box_);
      var line = el("span");
      add(line, entry && entry.text !== undefined ? entry.text : text(entry));
      if (entry && entry.group) {
        var group = el("span", "blk-meta");
        add(group, " · " + entry.group);
        line.appendChild(group);
      }
      label.appendChild(line);
      item.appendChild(label);
      list.appendChild(item);
    });
    box.appendChild(list);
    return box;
  }

  function drawForm(spec) {
    var form = el("form", "blk-form");
    form.addEventListener("submit", function (event) { event.preventDefault(); });
    if (spec.title) {
      var title = el("p", "blk-title");
      add(title, spec.title);
      form.appendChild(title);
    }
    var values = [];
    (spec.fields || []).forEach(function (field, index) {
      var row = el("div", "blk-field");
      var label = el("label");
      label.htmlFor = "blk-f-" + index;
      add(label, text(field.label) + (field.required ? " (required)" : ""));
      row.appendChild(label);
      var control;
      if (field.kind === "select" || field.kind === "radio") {
        control = el("select");
        control.id = "blk-f-" + index;
        (field.options || []).forEach(function (option) {
          var one = el("option");
          var optionValue = option && option.value !== undefined ? option.value : text(option);
          one.value = text(optionValue);
          add(one, option && option.label !== undefined ? text(option.label) : text(optionValue));
          control.appendChild(one);
        });
        if (field.value !== undefined) control.value = text(field.value);
      } else if (field.kind === "checkbox") {
        control = el("input");
        control.type = "checkbox";
        control.id = "blk-f-" + index;
      } else if (field.kind === "slider") {
        control = el("input");
        control.type = "range";
        control.id = "blk-f-" + index;
        if (isNumber(field.min)) control.min = String(field.min);
        if (isNumber(field.max)) control.max = String(field.max);
        if (isNumber(field.step)) control.step = String(field.step);
        control.value = isNumber(field.value) ? String(field.value) : "0";
      } else {
        control = field.multiline ? el("textarea") : el("input");
        if (!field.multiline) control.type = "text";
        control.id = "blk-f-" + index;
        if (field.placeholder) control.placeholder = field.placeholder;
        if (field.value !== undefined) control.value = text(field.value);
      }
      row.appendChild(control);
      values.push({ field: field, control: control });
      form.appendChild(row);
    });
    var send = el("button", "blk-button");
    send.type = "button";
    add(send, "Send");
    send.addEventListener("click", function () {
      var lines = [];
      values.forEach(function (pair) {
        var field = pair.field;
        var control = pair.control;
        var value = control.type === "checkbox" ? (control.checked ? "yes" : "no") : control.value;
        if (value === "" || value === undefined) return;
        lines.push(text(field.label) + ": " + value + (field.unit ? " " + field.unit : ""));
      });
      if (!lines.length) {
        add(form, " (nothing filled in)");
        return;
      }
      sendMessage((spec.title ? spec.title + "\n" : "") + lines.join("\n"));
    });
    form.appendChild(send);
    return form;
  }

  function drawCalculator(spec) {
    var box = el("div", "blk-calculator");
    var scope = {};
    var outputs = [];
    var bindings = [];

    (spec.inputs || []).forEach(function (input, index) {
      var row = el("div", "blk-field");
      var label = el("label");
      label.htmlFor = "blk-c-" + index;
      add(label, text(input.label) + (input.unit ? " (" + input.unit + ")" : ""));
      row.appendChild(label);
      var slider = el("input");
      slider.type = "range";
      slider.id = "blk-c-" + index;
      slider.min = String(isNumber(input.min) ? input.min : 0);
      slider.max = String(isNumber(input.max) ? input.max : 100);
      slider.step = String(isNumber(input.step) ? input.step : 1);
      slider.value = String(isNumber(input.value) ? input.value : 0);
      var readout = el("span", "blk-readout");
      add(readout, group(Number(slider.value)));
      row.appendChild(slider);
      row.appendChild(readout);
      box.appendChild(row);
      scope[input.id] = Number(slider.value);
      bindings.push({ input: input, slider: slider, readout: readout });
    });

    var grid = el("div", "blk-outputs");
    (spec.outputs || []).forEach(function (output) {
      var card = el("div", "blk-output");
      var label = el("p", "blk-kpi-label");
      add(label, text(output.label));
      card.appendChild(label);
      var value = el("p", "blk-kpi-value");
      card.appendChild(value);
      grid.appendChild(card);
      outputs.push({ spec: output, node: value });
    });
    box.appendChild(grid);

    var chartBox = el("div", "blk-calc-chart");
    box.appendChild(chartBox);

    function recompute() {
      outputs.forEach(function (one) {
        var result = evaluate(one.spec.formula, scope);
        one.node.textContent = "";
        if (result.error) {
          // The readable sentence the contract asks for, in place of the output.
          one.node.className = "blk-kpi-value blk-error";
          add(one.node, result.error);
        } else {
          one.node.className = "blk-kpi-value";
          add(one.node, group(result.value));
          if (one.spec.unit) {
            var unit = el("span", "blk-unit");
            add(unit, one.spec.unit);
            one.node.appendChild(unit);
          }
        }
      });
      drawCalculatorChart();
    }

    function axisValue(raw, fallback) {
      if (raw === undefined) return fallback;
      if (isNumber(raw)) return raw;
      var result = evaluate(String(raw), scope);
      return result.error ? fallback : result.value;
    }

    function drawCalculatorChart() {
      chartBox.textContent = "";
      var chart = spec.chart;
      if (!chart) return;
      var axis = chart.x || {};
      var from = axisValue(axis.from, 0);
      var to = axisValue(axis.to, 0);
      var step = Math.abs(axisValue(axis.step, 1)) || 1;
      var variable = axis.name || "y";
      var steps = [];
      if (to >= from) {
        for (var value = from; value <= to + 1e-9 && steps.length < 120; value += step) steps.push(value);
      }
      var series = (chart.series || []).map(function (one) {
        var data = steps.map(function (value) {
          var local = {};
          for (var key in scope) if (Object.prototype.hasOwnProperty.call(scope, key)) local[key] = scope[key];
          local[variable] = value;
          var result = evaluate(one.formula, local);
          return result.error ? null : result.value;
        });
        return { name: one.name, data: data };
      });
      if (!series.length) return;
      var labels = steps.map(function (value) { return group(value); });
      chartBox.appendChild(drawChart({
        kind: chart.kind || "line",
        title: chart.title,
        unit: chart.unit,
        x: labels,
        series: series
      }));
    }

    bindings.forEach(function (binding) {
      binding.slider.addEventListener("input", function () {
        var value = Number(binding.slider.value);
        scope[binding.input.id] = value;
        binding.readout.textContent = "";
        add(binding.readout, group(value));
        recompute();
      });
    });

    recompute();
    return box;
  }

  function drawSimulate(spec) {
    var box = el("div", "blk-simulate");
    if (spec.title) {
      var title = el("p", "blk-title");
      add(title, spec.title);
      box.appendChild(title);
    }
    var t = spec.t || {};
    var to = isNumber(t.to) ? t.to : 10;
    var step = isNumber(t.step) && t.step > 0 ? t.step : 1;
    var scope = {};
    for (var name in spec.values || {}) {
      if (Object.prototype.hasOwnProperty.call(spec.values, name)) scope[name] = spec.values[name];
    }
    var sliders = [];
    (spec.inputs || []).forEach(function (input, index) {
      var row = el("div", "blk-field");
      var label = el("label");
      label.htmlFor = "blk-s-" + index;
      add(label, text(input.label || input.name) + (input.unit ? " (" + input.unit + ")" : ""));
      row.appendChild(label);
      var slider = el("input");
      slider.type = "range";
      slider.id = "blk-s-" + index;
      slider.min = String(isNumber(input.min) ? input.min : 0);
      slider.max = String(isNumber(input.max) ? input.max : 100);
      slider.step = String(isNumber(input.step) ? input.step : 1);
      slider.value = String(isNumber(input.value) ? input.value : 0);
      row.appendChild(slider);
      box.appendChild(row);
      scope[input.name] = Number(slider.value);
      sliders.push({ input: input, slider: slider });
    });

    var stage = el("div", "blk-stage");
    var readout = el("p", "blk-meta");
    var play = el("button", "blk-button");
    play.type = "button";
    add(play, "Play");
    box.appendChild(stage);
    box.appendChild(readout);
    box.appendChild(play);

    var piles = (spec.view && spec.view.piles) || [];
    var per = spec.view && isNumber(spec.view.per) && spec.view.per > 0 ? spec.view.per : 1;

    function frame(time) {
      var local = {};
      for (var key in scope) if (Object.prototype.hasOwnProperty.call(scope, key)) local[key] = scope[key];
      local[t.name || "t"] = time;
      readout.textContent = "";
      add(readout, (t.name || "t") + " " + group(time) + (t.unit ? " " + t.unit : ""));
      stage.textContent = "";
      piles.forEach(function (pile, index) {
        var result = evaluate(pile.formula, local);
        var row = el("div", "blk-pile");
        var label = el("p", "blk-meta");
        add(label, text(pile.name) + (result.error ? "" : " · " + group(result.value) + (spec.unit ? " " + spec.unit : "")));
        row.appendChild(label);
        if (result.error) {
          row.appendChild(note(result.error));
          stage.appendChild(row);
          return;
        }
        var dots = el("div", "blk-dots");
        var count = Math.min(240, Math.max(0, Math.round(result.value / per)));
        for (var dot = 0; dot < count; dot++) {
          var one = el("span", "blk-dot");
          one.style.background = palette()[index % palette().length];
          dots.appendChild(one);
        }
        row.appendChild(dots);
        stage.appendChild(row);
      });
    }

    var running = false;
    play.addEventListener("click", function () {
      if (running) return;
      running = true;
      play.disabled = true;
      var time = isNumber(spec.view && spec.view.start) ? spec.view.start : 0;
      var speed = isNumber(t.speed) && t.speed > 0 ? t.speed : 1;
      var timer = window.setInterval(function () {
        time += step;
        if (time > to) {
          window.clearInterval(timer);
          running = false;
          play.disabled = false;
          time = to;
        }
        frame(time);
      }, Math.max(40, 1000 / (speed * 4)));
    });

    frame(isNumber(spec.view && spec.view.start) ? spec.view.start : 0);
    if (spec.source) box.appendChild(note(spec.source));
    return box;
  }

  function drawCallout(spec) {
    var box = el("div", "blk-callout " + text(spec.tone || "info"));
    var head = el("p", "blk-row-title");
    head.appendChild(icon(spec.tone === "warn" ? "alert" : spec.tone === "tip" ? "spark" : "info"));
    if (spec.title) add(head, spec.title);
    box.appendChild(head);
    var body = el("p");
    rich(body, spec.text);
    box.appendChild(body);
    return box;
  }

  function drawActions(spec) {
    var row = el("div", "blk-actions");
    (spec.items || []).forEach(function (item) {
      row.appendChild(actionButton(text(item.label), item.run));
    });
    return row;
  }

  function drawTiles(spec) {
    var grid = el("div", "blk-tiles");
    (spec.items || []).forEach(function (tile) {
      var card = el("button", "blk-tile");
      card.type = "button";
      if (tile.image) {
        var photo = el("img", "blk-tile-image");
        photo.src = tile.image;
        photo.alt = "";
        photo.loading = "lazy";
        photo.referrerPolicy = "no-referrer";
        card.appendChild(photo);
      } else if (tile.icon) {
        card.appendChild(icon(tile.icon));
      }
      var head = el("p", "blk-row-title");
      add(head, text(tile.title));
      card.appendChild(head);
      if (tile.subtitle) {
        var subtitle = el("p", "blk-meta");
        add(subtitle, tile.subtitle);
        card.appendChild(subtitle);
      }
      card.addEventListener("click", function () {
        if (tile.run && sendMessage(tile.run)) return;
        if (tile.ask) fillComposer(tile.ask);
      });
      grid.appendChild(card);
    });
    return grid;
  }

  function drawImages(spec) {
    var strip = el("div", "blk-images");
    if (spec.title) {
      var title = el("p", "blk-title");
      add(title, spec.title);
      strip.appendChild(title);
    }
    (spec.images || []).forEach(function (one) {
      var figure = el("figure", "blk-photo");
      var photo = el("img");
      photo.src = one.url;
      photo.alt = text(one.caption);
      photo.loading = "lazy";
      photo.referrerPolicy = "no-referrer";
      figure.appendChild(photo);
      if (one.caption) {
        var caption = el("figcaption");
        add(caption, one.caption);
        figure.appendChild(caption);
      }
      if (one.source) {
        var source = el("span", "blk-meta");
        add(source, one.source);
        figure.appendChild(source);
      }
      strip.appendChild(figure);
    });
    return strip;
  }

  function drawSource(spec) {
    var line = el("p", "blk-source");
    if (spec.url) {
      var link = anchor(text(spec.text), spec.url);
      line.appendChild(link);
    } else {
      add(line, text(spec.text));
    }
    return line;
  }

  function drawStat(spec) {
    var box = el("div", "blk-stat");
    var label = el("p", "blk-kpi-label");
    add(label, text(spec.label));
    box.appendChild(label);
    var value = el("p", "blk-kpi-value");
    add(value, isNumber(spec.value) ? group(spec.value) : text(spec.value));
    if (spec.unit) {
      var unit = el("span", "blk-unit");
      add(unit, spec.unit);
      value.appendChild(unit);
    }
    box.appendChild(value);
    if (isNumber(spec.change)) {
      var change = el("span", "blk-change" + (spec.change < 0 ? " down" : " up"));
      add(change, (spec.change > 0 ? "+" : "") + group(spec.change) + (spec.change_unit || ""));
      box.appendChild(change);
    }
    return box;
  }

  function drawBar(spec) {
    var box = el("div", "blk-bar-block");
    var label = el("p", "blk-kpi-label");
    add(label, text(spec.label));
    box.appendChild(label);
    var max = isNumber(spec.max) && spec.max > 0 ? spec.max : 100;
    var share = Math.max(0, Math.min(1, spec.value / max));
    var track = el("div", "blk-track");
    var fill = el("div", "blk-fill");
    fill.style.width = (share * 100).toFixed(1) + "%";
    track.appendChild(fill);
    box.appendChild(track);
    var line = el("p", "blk-meta");
    add(line, group(spec.value) + " / " + group(max) + (spec.unit ? " " + spec.unit : ""));
    box.appendChild(line);
    return box;
  }

  function drawImage(spec) {
    var figure = el("figure", "blk-photo");
    var photo = el("img");
    photo.src = spec.url;
    photo.alt = text(spec.caption);
    photo.loading = "lazy";
    photo.referrerPolicy = "no-referrer";
    figure.appendChild(photo);
    if (spec.caption) {
      var caption = el("figcaption");
      add(caption, spec.caption);
      figure.appendChild(caption);
    }
    return figure;
  }

  function drawButton(spec) {
    if (spec.url) return anchor(text(spec.label), spec.url);
    return actionButton(text(spec.label), spec.run);
  }

  function drawHeading(spec) {
    var head = el("h4", "blk-heading");
    add(head, text(spec.text));
    return head;
  }

  function drawText(spec) {
    var body = el("p", "blk-text");
    rich(body, spec.text);
    return body;
  }

  function drawDivider() {
    return el("hr", "blk-divider");
  }

  function drawBadge(spec) {
    var pill = el("span", "blk-badge " + text(spec.tone || ""));
    add(pill, text(spec.text));
    return pill;
  }

  function drawLink(spec) {
    var line = el("p", "blk-link-line");
    line.appendChild(anchor(text(spec.text), spec.url));
    return line;
  }

  /** Bytes as a person reads them: 512 B, 46 KB, 2.4 MB. A file card never shows a raw count. */
  function fileSize(value) {
    var n = Number(value);
    if (!isFinite(n) || n < 0) return "";
    if (n < 1024) return n + " B";
    if (n < 1024 * 1024) return (n / 1024).toFixed(n < 10 * 1024 ? 1 : 0) + " KB";
    if (n < 1024 * 1024 * 1024) return (n / (1024 * 1024)).toFixed(1) + " MB";
    return (n / (1024 * 1024 * 1024)).toFixed(1) + " GB";
  }

  /**
   * A file the host holds. The card is a signpost, not a fetch: the Download button is a plain
   * anchor to the signed link, so the browser's own download (with Range, resume and the host's
   * Content-Disposition) is what saves the bytes.
   */
  function drawFile(spec) {
    var card = el("div", "blk-file");
    var icon = el("span", "blk-file-icon");
    add(icon, "📄");
    card.appendChild(icon);
    var body = el("div", "blk-file-body");
    var name = el("div", "blk-file-name");
    add(name, text(spec.name));
    body.appendChild(name);
    var meta = [];
    var size = fileSize(spec.size);
    if (size) meta.push(size);
    if (spec.mime) meta.push(String(spec.mime));
    if (spec.title) meta.push(String(spec.title));
    if (meta.length) {
      var line = el("div", "blk-file-meta");
      add(line, meta.join(" · "));
      body.appendChild(line);
    }
    card.appendChild(body);
    card.appendChild(anchor("Download", spec.url));
    return card;
  }

  /** A row of chips: a short string, or `{text, tone: "accent"}`. */
  function chipsOf(items) {
    var chips = el("div", "blk-chips");
    (items || []).forEach(function (chip) {
      var one = el("span", "blk-chip" + (chip && chip.tone === "accent" ? " accent" : ""));
      add(one, chip && chip.text !== undefined ? chip.text : text(chip));
      chips.appendChild(one);
    });
    return chips;
  }

  // The table the guard reads. One key per `type` in `docs/BLOCKS.md`.
  var RENDER = {
    "section": drawSection,
    "row": function (spec) { return childrenBlock(spec, "blk-children row"); },
    "grid": function (spec) { return childrenBlock(spec, "blk-children grid"); },
    "columns": function (spec) { return childrenBlock(spec, "blk-children columns"); },
    "tabs": drawTabs,
    "include": drawInclude,
    "chart": drawChart,
    "kpis": drawKpis,
    "table": drawTable,
    "list": drawList,
    "heatmap": drawHeatmap,
    "progress": drawProgress,
    "streak": drawStreak,
    "timeline": drawTimeline,
    "flow": drawFlow,
    "steps": drawSteps,
    "layers": drawLayers,
    "flip": drawFlip,
    "checklist": drawChecklist,
    "form": drawForm,
    "calculator": drawCalculator,
    "simulate": drawSimulate,
    "callout": drawCallout,
    "actions": drawActions,
    "tiles": drawTiles,
    "images": drawImages,
    "source": drawSource,
    "file": drawFile,
    "heading": drawHeading,
    "text": drawText,
    "stat": drawStat,
    "divider": drawDivider,
    "badge": drawBadge,
    "link": drawLink,
    "button": drawButton,
    "image": drawImage,
    "bar": drawBar
  };

  /** One block, into `parent`. An unknown type is a sentence, never a blank space. */
  function drawBlock(parent, spec, index) {
    if (!spec || typeof spec !== "object" || typeof spec.type !== "string") {
      parent.appendChild(note("Block " + index + " has no type this page draws."));
      return;
    }
    var render = RENDER[spec.type];
    if (!render) {
      parent.appendChild(note("Block " + index + " is a `" + spec.type + "`, which this page does not draw."));
      return;
    }
    var node;
    try {
      node = render(spec, index);
    } catch (error) {
      node = note("Block " + index + " (" + spec.type + ") could not be drawn: " + error.message);
    }
    if (node) parent.appendChild(node);
  }

  function drawInto(parent, blocks) {
    (blocks || []).forEach(function (spec, index) { drawBlock(parent, spec, index); });
    return parent;
  }

  /** A whole block card: the block list, or the host's own sentence explaining why there is none. */
  function drawBlocks(container, card) {
    container.textContent = "";
    var blocks = card && card.blocks;
    if (!Array.isArray(blocks) || !blocks.length) {
      container.appendChild(note("This card has no blocks to draw."));
      return;
    }
    var holder = el("div", "blk-card");
    drawInto(holder, blocks);
    container.appendChild(holder);
  }

  // ---------------------------------------------------------------------------------------------
  // The native `card.v1` kinds: `approval`, `task`, `draft-email`.
  //
  // The contract is `Sources/DuneCards/CardModel.swift` (what a document means) and
  // `CardView.swift` (the order it reads in): a heading, the one-line lead or else the body blocks,
  // the resolved note, then the kind's own controls. A value is only ever drawn through
  // `textContent`, and a field the file left out is not drawn at all rather than shown empty — the
  // same two rules the apps keep.
  // ---------------------------------------------------------------------------------------------

  /** A string with its kinds of whitespace trimmed, or "": the apps' `Card.trimmed`. */
  function word(value) {
    return typeof value === "string" ? value.replace(/^\s+|\s+$/g, "") : "";
  }

  /** The card's shell: the block card's own column, border and padding, with one kind's class. */
  function cardShell(kindClass) {
    return el("div", "blk-card " + kindClass);
  }

  /** `Card.leadText`: exactly one text block, under 200 characters, on one line. */
  function leadText(card) {
    var body = card.body;
    if (!Array.isArray(body) || body.length !== 1) return null;
    var only = body[0];
    if (!only || word(only.type).toLowerCase() !== "text") return null;
    var line = word(only.text);
    if (!line || line.length >= 200 || line.indexOf("\n") >= 0) return null;
    return line;
  }

  /** One label/value row, drawn the way both an approval's `kv` and its `fields` draw it. */
  function cardRow(label, value) {
    var row = el("div", "card-row");
    var name = el("span", "card-row-label");
    name.textContent = label;
    var body = el("span", "card-row-value");
    body.textContent = value;
    row.appendChild(name);
    row.appendChild(body);
    return row;
  }

  function cardRows(pairs) {
    var box = el("div", "card-rows");
    pairs.forEach(function (pair) { box.appendChild(cardRow(pair[0], pair[1])); });
    return box;
  }

  /** The body blocks: `text` paragraphs, `kv` arrays and `fields` objects; anything else is
   *  skipped, never fatal, exactly as `CardModel.bodyBlock` drops it. */
  function cardBody(parent, card) {
    var lead = leadText(card);
    if (lead !== null) {
      var line = el("p", "card-lead");
      line.textContent = lead;
      parent.appendChild(line);
      return;
    }
    (card.body || []).forEach(function (block) {
      if (!block || typeof block !== "object") return;
      var type = word(block.type).toLowerCase();
      if (type === "text") {
        if (typeof block.text !== "string" || !word(block.text)) return;
        var para = el("p", "card-text");
        // A paragraph's own line breaks are content, so they are kept (`white-space: pre-wrap`).
        para.textContent = block.text;
        parent.appendChild(para);
      } else if (type === "kv") {
        var kv = [];
        (block.rows || []).forEach(function (pair) {
          if (!pair || pair.length < 2) return;
          if (!word(pair[0])) return;
          kv.push([word(pair[0]), typeof pair[1] === "string" ? word(pair[1]) : text(pair[1])]);
        });
        if (kv.length) parent.appendChild(cardRows(kv));
      } else if (type === "fields") {
        var fields = [];
        (block.items || []).forEach(function (item) {
          if (!item || typeof item !== "object") return;
          if (!word(item.label)) return;
          fields.push([word(item.label), typeof item.value === "string" ? word(item.value) : text(item.value)]);
        });
        if (fields.length) parent.appendChild(cardRows(fields));
      }
    });
  }

  /** The chip a `task` carries: the bot's own label when it wrote one, else the state's word. */
  var STATUS_WORDS = {
    pending: "Pending",
    running: "Running",
    done: "Done",
    error: "Error",
    "awaiting-approval": "Awaiting approval"
  };
  var STATUS_GLYPHS = {
    pending: "clock",
    running: "clock",
    done: "check",
    error: "alert",
    "awaiting-approval": "clock"
  };

  function statusChip(card) {
    var status = card.status;
    if (!status || typeof status !== "object") return null;
    var state = word(status.state).toLowerCase();
    if (!state) return null;
    var words = word(status.label) || STATUS_WORDS[state] || state;
    var chip = el("span", "card-status " + state.replace(/[^a-z-]/g, ""));
    chip.appendChild(icon(STATUS_GLYPHS[state] || "info"));
    var label = el("span");
    label.textContent = words;
    chip.appendChild(label);
    chip.setAttribute("title", "Status: " + words);
    return chip;
  }

  /** `Card.resolvedLabel`: the label of the action the file says was chosen, or the verbatim one. */
  function resolvedLabel(card) {
    var resolved = card.resolved;
    if (!resolved || typeof resolved !== "object") return "";
    var chosen = word(resolved.action);
    if (!chosen) return "";
    var found = "";
    (card.actions || []).forEach(function (action) {
      if (found || !action) return;
      var label = word(action.label);
      var send = word(action.send);
      if (chosen === label || chosen === send || chosen.split("\n")[0] === send) found = label;
    });
    return found || chosen;
  }

  function resolvedNote(label) {
    var line = el("p", "card-resolved");
    line.appendChild(icon("check"));
    var words = el("span");
    words.textContent = "Resolved: " + label;
    line.appendChild(words);
    return line;
  }

  /**
   * One press of a card's button, sent as a chat message: the composer's own form, fed its own
   * field — the same call `app.js` makes for Enter. The page does not answer a host-side card
   * itself; the bot's `send` text is the whole of what it has to say.
   */
  function sendAsMessage(words) {
    var composer = document.getElementById("composer");
    if (!composer) return false;
    var box = composer.querySelector("textarea");
    if (!box || box.disabled) return false;
    box.value = words;
    box.dispatchEvent(new Event("input", { bubbles: true }));
    if (box.value.trim()) composer.requestSubmit();
    return true;
  }

  /** The card's buttons: the file's own order, up to the three the host allows. A resolved card's
   *  buttons are locked and the chosen one is ticked, so "answer once" reads on the page too. */
  function actionRow(card) {
    var actions = card.actions || [];
    if (!Array.isArray(actions) || !actions.length) return null;
    var answered = resolvedLabel(card);
    var row = el("div", "card-actions");
    actions.forEach(function (action) {
      if (!action || typeof action !== "object") return;
      var label = word(action.label);
      var send = word(action.send);
      if (!label || !send) return;
      var style = word(action.style).toLowerCase();
      var chosen = answered !== "" && (label === answered);
      var button = el("button", "card-action" +
        (style === "primary" || style === "danger" ? " " + style : "") +
        (chosen ? " chosen" : ""));
      button.type = "button";
      if (chosen) button.appendChild(icon("check"));
      var words = el("span");
      words.textContent = label;
      button.appendChild(words);
      if (answered !== "") {
        button.disabled = true;
      } else {
        button.addEventListener("click", function () { sendAsMessage(send); });
      }
      row.appendChild(button);
    });
    return row.children.length ? row : null;
  }

  /** The heading a draft draws: its subject when the file wrote one, else the card's title. */
  function cardHeading(card) {
    var email = card.email && typeof card.email === "object" ? card.email : {};
    return word(email.subject) || word(card.title);
  }

  function headingNode(label) {
    var heading = el("h3", "blk-heading");
    heading.textContent = label;
    return heading;
  }

  /** One native card into `container`, in the order `CardView` reads it. */
  function drawNative(container, card, build) {
    container.textContent = "";
    container.appendChild(build(card));
  }

  function drawApproval(container, card) {
    drawNative(container, card, function () {
      // No status chip: an approval's buttons *are* its status, and the spec says not to repeat it.
      var box = cardShell("card-approval");
      var heading = word(card.title);
      if (heading) box.appendChild(headingNode(heading));
      cardBody(box, card);
      var answered = resolvedLabel(card);
      if (answered) box.appendChild(resolvedNote(answered));
      var row = actionRow(card);
      if (row) box.appendChild(row);
      return box;
    });
  }

  function drawTask(container, card) {
    drawNative(container, card, function () {
      var box = cardShell("card-task");
      var chip = statusChip(card);
      if (chip) box.appendChild(chip);
      var heading = word(card.title);
      if (heading) box.appendChild(headingNode(heading));
      cardBody(box, card);
      var answered = resolvedLabel(card);
      if (answered) box.appendChild(resolvedNote(answered));
      var row = actionRow(card);
      if (row) box.appendChild(row);
      return box;
    });
  }

  /** What a draft puts on the clipboard: the same four values, as a mail you could paste. */
  function draftText(card) {
    var email = card.email && typeof card.email === "object" ? card.email : {};
    var lines = [];
    if (word(email.to)) lines.push("To: " + word(email.to));
    if (word(email.cc)) lines.push("Cc: " + word(email.cc));
    var subject = word(email.subject) || word(card.title);
    if (subject) lines.push("Subject: " + subject);
    var body = typeof email.bodyText === "string" ? email.bodyText : "";
    return (lines.join("\n") + (lines.length ? "\n\n" : "") + body).replace(/\s+$/, "");
  }

  /** The platform's own copy command, for a page that is not a secure context. */
  function legacyCopy(value) {
    var area = document.createElement("textarea");
    area.value = value;
    area.setAttribute("readonly", "");
    area.className = "copy-buffer";
    document.body.appendChild(area);
    area.select();
    var copied = false;
    try { copied = document.execCommand("copy"); } catch (error) { copied = false; }
    document.body.removeChild(area);
    return copied;
  }

  function putOnClipboard(value) {
    if (navigator.clipboard && navigator.clipboard.writeText) {
      return navigator.clipboard.writeText(value).then(function () { return true; }, function () {
        return legacyCopy(value);
      });
    }
    return Promise.resolve(legacyCopy(value));
  }

  function drawDraft(container, card) {
    drawNative(container, card, function () {
      var box = cardShell("card-draft");
      var eyebrow = el("p", "card-eyebrow");
      eyebrow.appendChild(icon("mail"));
      add(eyebrow, "Draft email");
      box.appendChild(eyebrow);
      var heading = cardHeading(card);
      if (heading) box.appendChild(headingNode(heading));
      var email = card.email && typeof card.email === "object" ? card.email : null;
      if (email) {
        if (word(email.to)) box.appendChild(cardRow("To", word(email.to)));
        if (word(email.cc)) box.appendChild(cardRow("Cc", word(email.cc)));
        if (typeof email.bodyText === "string" && word(email.bodyText)) {
          var body = el("div", "card-mail-body");
          body.textContent = email.bodyText;
          body.setAttribute("role", "region");
          body.setAttribute("aria-label", "Email body");
          box.appendChild(body);
        }
      }
      var answered = resolvedLabel(card);
      if (answered) box.appendChild(resolvedNote(answered));
      // A draft is copied, never sent: the page cannot compose mail, and pretending to send one
      // would tell the bot something the owner did not do.
      var copy = el("button", "card-copy");
      copy.type = "button";
      copy.appendChild(icon("note"));
      add(copy, "Copy");
      copy.addEventListener("click", function () {
        putOnClipboard(draftText(card)).then(function (copied) {
          if (!copied) return;
          var was = copy.textContent;
          copy.textContent = "Copied";
          copy.setAttribute("data-done", "1");
          window.setTimeout(function () {
            copy.textContent = was;
            copy.removeAttribute("data-done");
          }, 1400);
        });
      });
      box.appendChild(copy);
      return box;
    });
  }

  /** Every kind this file draws, by the `kind` the document names. */
  var CARD_RENDER = {
    "blocks": drawBlocks,
    "approval": drawApproval,
    "task": drawTask,
    "draft-email": drawDraft
  };

  /**
   * One whole card, whichever kind it is. The document's own `kind` decides, because the card file
   * is authoritative; a kind with no renderer is the host's one sentence, never a blank space and
   * never the marker the bot wrote.
   */
  function draw(container, card) {
    var kind = card && typeof card === "object" ? word(card.kind).toLowerCase() : "";
    var render = CARD_RENDER[kind];
    if (!render) {
      drawFailure(container, "Card not available");
      return;
    }
    render(container, card);
  }

  function drawFailure(container, message) {
    container.textContent = "";
    var box = el("div", "blk-card blk-failed");
    add(box, message);
    container.appendChild(box);
  }

  // ---------------------------------------------------------------------------------------------
  // Hydration: every `<div class="blocks" data-card="…">` the server left in the transcript.
  // ---------------------------------------------------------------------------------------------

  function hydrate() {
    var thread = document.getElementById("thread");
    // A bot conversation names its bot on the thread; a room has no single bot, so each slot carries
    // the speaker whose home holds its card (`data-bot`), and the thread is only the fallback.
    var fallback = thread ? thread.getAttribute("data-bot") : null;
    var slots = document.querySelectorAll("[data-card]");
    for (var i = 0; i < slots.length; i++) {
      (function (slot) {
        // A slot names the kind its marker claimed. A kind with no renderer here keeps the server's
        // "Card not available" line: fetching a card this file cannot draw would only replace one
        // wrong sentence with another.
        var kind = word(slot.getAttribute("data-kind")).toLowerCase();
        if (!CARD_RENDER[kind]) return;
        var id = slot.getAttribute("data-card");
        var bot = slot.getAttribute("data-bot") || fallback;
        if (!id || !bot) return;
        var url = "/app/bots/" + encodeURIComponent(bot) + "/cards/" + encodeURIComponent(id);
        fetch(url, { credentials: "same-origin", headers: { Accept: "application/json" } })
          .then(function (response) {
            return response.json().then(function (body) {
              if (!response.ok) throw new Error(body && body.detail ? body.detail : "this card could not be drawn");
              return body;
            });
          })
          .then(function (body) { draw(slot, body && body.card); })
          .catch(function (error) { drawFailure(slot, error.message || "this card could not be drawn"); });
      })(slots[i]);
    }
  }

  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", hydrate);
  else hydrate();

  // The page's own tabs and the tests reach them through this one name.
  window.DuneBlocks = {
    draw: draw,
    evaluateFormula: evaluate,
    types: Object.keys(RENDER),
    cards: Object.keys(CARD_RENDER)
  };
})();
