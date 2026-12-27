// Restore <thinking>...</thinking> blocks leaked by relay stations into standard
// OpenAI reasoning fields without touching responses that contain no such tags.
//
// - Non-streaming: onResponse only transforms content whose first non-whitespace
//   characters are exactly <thinking>.
// - Streaming: onStreamEvent only recognizes a leading <thinking> block. Once
//   normal answer content starts, later content is passed through untouched.

const OPEN_TAG = "<thinking>";
const CLOSE_TAG = "</thinking>";

function isWhitespace(ch) {
  return ch === " " || ch === "\t" || ch === "\n" || ch === "\r";
}

function suffixPrefixLength(text, tag) {
  const max = Math.min(text.length, tag.length - 1);
  for (let len = max; len > 0; len--) {
    if (text.endsWith(tag.slice(0, len))) return len;
  }
  return 0;
}

function pushDelta(deltas, key, text) {
  if (!text) return;
  const last = deltas.length ? deltas[deltas.length - 1] : null;
  if (last && last[key] !== undefined && Object.keys(last).length === 1) {
    last[key] += text;
  } else {
    const delta = {};
    delta[key] = text;
    deltas.push(delta);
  }
}

function firstNonWhitespaceIndex(text) {
  let i = 0;
  while (i < text.length && isWhitespace(text.charAt(i))) i++;
  return i;
}

function splitTaggedContent(text) {
  let rest = text;
  let content = "";
  let reasoning = "";
  let inside = false;
  let found = false;
  while (rest.length > 0) {
    if (!inside) {
      const idx = rest.indexOf(OPEN_TAG);
      if (idx === -1) {
        content += rest;
        break;
      }
      found = true;
      content += rest.slice(0, idx);
      rest = rest.slice(idx + OPEN_TAG.length);
      inside = true;
    } else {
      const idx = rest.indexOf(CLOSE_TAG);
      if (idx === -1) {
        reasoning += rest;
        break;
      }
      found = true;
      reasoning += rest.slice(0, idx);
      rest = rest.slice(idx + CLOSE_TAG.length);
      inside = false;
    }
  }
  return { content: content, reasoning: reasoning, found: found };
}

export function onResponse(ctx) {
  const json = ctx.originalJson;
  if (!json || !Array.isArray(json.choices)) return undefined;
  let changed = false;
  const choices = json.choices.map((choice) => {
    const msg = choice && choice.message;
    if (!msg || typeof msg !== "object") return choice;
    let content = typeof msg.content === "string" ? msg.content : null;
    let existing = typeof msg.reasoning_content === "string" ? msg.reasoning_content : "";
    let extracted = "";
    let choiceChanged = false;
    if (content !== null && content.startsWith(OPEN_TAG, firstNonWhitespaceIndex(content))) {
      const parsed = splitTaggedContent(content);
      if (parsed.found) {
        content = parsed.content;
        extracted = parsed.reasoning;
        choiceChanged = true;
      }
    }
    if (existing.includes(OPEN_TAG) || existing.includes(CLOSE_TAG)) {
      existing = existing.split(OPEN_TAG).join("").split(CLOSE_TAG).join("");
      choiceChanged = true;
    }
    if (!choiceChanged) return choice;
    changed = true;
    const merged = existing + extracted;
    const patched = { ...msg };
    if (content !== null) patched.content = content;
    if (merged.length > 0 || msg.reasoning_content !== undefined) {
      patched.reasoning_content = merged;
    }
    return { ...choice, message: patched };
  });
  if (!changed) return undefined;
  return { kind: "replaceJson", body: { ...json, choices: choices } };
}

export function onStreamEvent(ctx) {
  let event;
  try {
    event = JSON.parse(ctx.event.data);
  } catch (_err) {
    return { kind: "continue" };
  }
  const choice = event && Array.isArray(event.choices) ? event.choices[0] : null;
  const delta = choice && choice.delta && typeof choice.delta === "object" ? choice.delta : null;
  if (!delta) return { kind: "continue" };
  const content = typeof delta.content === "string" ? delta.content : "";
  const finish = choice.finish_reason !== null && choice.finish_reason !== undefined;
  const state = ctx.responseState || {};
  const initialPending = typeof state.pending === "string" ? state.pending : "";
  const initialInThinking = state.inThinking === true;
  const initialStarted = state.started === true;
  let pending = initialPending;
  let inThinking = initialInThinking;
  let started = initialStarted;
  if (!content && !finish) return { kind: "continue" };
  if (!content && finish) {
    if (!pending) return { kind: "continue" };
    const flushed = [];
    pushDelta(flushed, inThinking ? "reasoningContent" : "content", pending);
    return {
      kind: "emitDeltas",
      deltas: flushed,
      statePatch: { pending: "", inThinking: inThinking, started: started || !inThinking },
    };
  }
  if (!inThinking && started) {
    return { kind: "continue" };
  }

  const hadPending = pending.length > 0;
  let changed = hadPending || inThinking;
  const deltas = [];
  let rest = pending + content;
  pending = "";

  while (rest.length > 0) {
    if (inThinking) {
      const idx = rest.indexOf(CLOSE_TAG);
      if (idx !== -1) {
        changed = true;
        if (idx > 0) pushDelta(deltas, "reasoningContent", rest.slice(0, idx));
        rest = rest.slice(idx + CLOSE_TAG.length);
        inThinking = false;
        started = true;
        continue;
      }
      const hold = suffixPrefixLength(rest, CLOSE_TAG);
      const emit = rest.slice(0, rest.length - hold);
      if (emit) pushDelta(deltas, "reasoningContent", emit);
      pending = rest.slice(rest.length - hold);
      rest = "";
    } else if (!started) {
      let i = 0;
      while (i < rest.length && isWhitespace(rest.charAt(i))) i++;
      if (i > 0) {
        pushDelta(deltas, "content", rest.slice(0, i));
        rest = rest.slice(i);
        if (!rest.length) break;
      }
      if (rest.indexOf(OPEN_TAG) === 0) {
        changed = true;
        rest = rest.slice(OPEN_TAG.length);
        inThinking = true;
        continue;
      }
      if (OPEN_TAG.startsWith(rest)) {
        changed = true;
        pending = rest;
        rest = "";
        break;
      }
      started = true;
      pushDelta(deltas, "content", rest);
      rest = "";
    } else {
      pushDelta(deltas, "content", rest);
      rest = "";
    }
  }

  if (finish && pending) {
    pushDelta(deltas, inThinking ? "reasoningContent" : "content", pending);
    pending = "";
    changed = true;
  }

  const stateChanged =
    pending !== initialPending || inThinking !== initialInThinking || started !== initialStarted;
  const nextState = { pending: pending, inThinking: inThinking, started: started };
  if (!changed) {
    if (!stateChanged) return { kind: "continue" };
    return { kind: "continue", statePatch: nextState };
  }
  if (deltas.length === 0) {
    return { kind: "dropDelta", statePatch: nextState };
  }
  return {
    kind: "emitDeltas",
    deltas: deltas,
    statePatch: nextState,
  };
}
