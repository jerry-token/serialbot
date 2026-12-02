// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
import { useEffect, useMemo, useState } from "react";
import {
  type Backend,
  type BuiltFrame,
  errorMessage,
  type FormField,
  type Protocol,
  type ProtocolTemplate,
} from "../api";
import type { Strings } from "../i18n";

/** How long typing pauses before the frame is built again. */
export const BUILD_DELAY_MS = 150;

/** Where a description comes from: one of the user's files or a template. */
export type BuilderSource = `user:${string}` | `template:${string}`;

interface Props {
  t: Strings;
  backend: Backend;
  lang: "en" | "zh";
  /** The protocols of the frames window; the user's own can build frames. */
  protocols: Protocol[];
  /** What to start with. */
  initial: BuilderSource;
  /** The port to send to, or null when none is open. */
  session: { id: number; label: string } | null;
  /** Copies text to the clipboard. */
  copy: (text: string) => Promise<void>;
  onClose: () => void;
}

/** What to start building with, given the frames window's protocol. */
export function builderSourceFor(protocol: string | null, protocols: Protocol[]): BuilderSource {
  if (protocol?.startsWith("user:")) return protocol as BuilderSource;
  if (protocol === "modbus-rtu") return "template:modbus-requests";
  const mine = protocols.find((p) => p.id.startsWith("user:") && !p.error);
  return mine ? (mine.id as BuilderSource) : "template:example";
}

/**
 * Builds a frame from field values: pick one of the user's descriptions or
 * a template, fill in the fields (the length, counts and the checksum are
 * worked out), see the bytes and how they decode, then send them to the
 * frames window's port or copy them. The frame is built again after every
 * change; a value that does not fit is named instead.
 */
export function FrameBuilder({ t, backend, lang, protocols, initial, session, copy, onClose }: Props) {
  const [source, setSource] = useState<BuilderSource>(initial);
  const [templates, setTemplates] = useState<ProtocolTemplate[]>([]);
  const [text, setText] = useState<string | null>(null);
  const [form, setForm] = useState<FormField[]>([]);
  const [values, setValues] = useState<Record<string, string>>({});
  const [built, setBuilt] = useState<BuiltFrame | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);

  useEffect(() => {
    let gone = false;
    backend.protocolTemplates(lang).then(
      (list) => !gone && setTemplates(list),
      (e: unknown) => !gone && setProblem(errorMessage(e)),
    );
    return () => {
      gone = true;
    };
  }, [backend, lang]);

  // The description, then its form; a template brings its sample values.
  useEffect(() => {
    let gone = false;
    setNote(null);
    // A template this version does not have: start with the first one.
    const first = templates[0];
    if (source.startsWith("template:") && first && !templates.some((x) => `template:${x.id}` === source)) {
      setSource(`template:${first.id}`);
      return;
    }
    const load = async (): Promise<{ text: string; sample: Record<string, string> }> => {
      if (source.startsWith("template:")) {
        const template = templates.find((x) => `template:${x.id}` === source) ?? first;
        return { text: template?.text ?? "", sample: Object.fromEntries(template?.sample ?? []) };
      }
      return { text: (await backend.protocolSource(source)).text, sample: {} };
    };
    if (source.startsWith("template:") && templates.length === 0) return;
    load()
      .then(async ({ text, sample }) => {
        const fields = await backend.frameForm(text);
        if (gone) return;
        setText(text);
        setForm(fields);
        setValues(sample);
        setProblem(null);
      })
      .catch((e: unknown) => {
        if (gone) return;
        setText(null);
        setForm([]);
        setBuilt(null);
        setProblem(errorMessage(e));
      });
    return () => {
      gone = true;
    };
  }, [backend, source, templates]);

  useEffect(() => {
    if (text === null) return;
    let gone = false;
    const timer = setTimeout(() => {
      backend.buildFrame(text, values, lang).then(
        (frame) => {
          if (gone) return;
          setBuilt(frame);
          setProblem(null);
        },
        (e: unknown) => {
          if (gone) return;
          setBuilt(null);
          setProblem(errorMessage(e));
        },
      );
    }, BUILD_DELAY_MS);
    return () => {
      gone = true;
      clearTimeout(timer);
    };
  }, [backend, text, values, lang]);

  // Fields the decoded frame holds; others are left out by their `when`.
  const present = useMemo(
    () => new Set(built?.frame?.fields.map((f) => f.name) ?? []),
    [built],
  );
  const mine = protocols.filter((p) => p.id.startsWith("user:") && !p.error);

  const send = () => {
    if (!built || !session) return;
    backend.writeData(session.id, Uint8Array.from(built.bytes)).then(
      () => setNote(t.builderSent(built.bytes.length, session.label)),
      (e: unknown) => setNote(errorMessage(e)),
    );
  };

  return (
    <section className="protocol-editor frame-builder" aria-label={t.frameBuilder}>
      <div className="frames-bar">
        <label>
          {t.builderFrom}
          <select
            aria-label={t.builderFrom}
            value={source}
            onChange={(e) => setSource(e.target.value as BuilderSource)}
          >
            {mine.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
            {templates.map((x) => (
              <option key={x.id} value={`template:${x.id}`}>
                {x.name}
              </option>
            ))}
          </select>
        </label>
        <button type="button" onClick={onClose}>
          {t.protocolClose}
        </button>
        {note && (
          <span className="muted" role="status">
            {note}
          </span>
        )}
      </div>
      <div className="protocol-editor-body">
        <div className="builder-fields">
          {form.map((field) => {
            const id = `field-${field.name}`;
            const unused = built?.frame && field.when.length > 0 && !present.has(field.name);
            const hint =
              field.fill?.kind === "length"
                ? t.builderAuto
                : field.fill?.kind === "countOf"
                  ? t.builderCountOf(field.fill.of)
                  : field.kind === "bytes"
                    ? "01 02 FF"
                    : "";
            return (
              <label key={field.name} className={unused ? "muted" : undefined}>
                <span>
                  {field.name}
                  {unused && <em> · {t.builderNotUsed}</em>}
                </span>
                <span className="builder-input">
                  <input
                    aria-label={field.name}
                    list={field.values.length > 0 ? `${id}-values` : undefined}
                    spellCheck={false}
                    placeholder={hint}
                    value={values[field.name] ?? ""}
                    onChange={(e) => setValues((v) => ({ ...v, [field.name]: e.target.value }))}
                  />
                  {field.unit && <span className="muted">{field.unit}</span>}
                </span>
                {field.values.length > 0 && (
                  <datalist id={`${id}-values`}>
                    {field.values.map(([raw, name]) => (
                      <option key={raw} value={name} />
                    ))}
                  </datalist>
                )}
              </label>
            );
          })}
        </div>
        <div className="protocol-preview">
          <span className="muted">{t.builderBytes}</span>
          {problem ? (
            <p className="error">{problem}</p>
          ) : (
            built && (
              <>
                <code className="frame-bytes">{built.hex}</code>
                {built.frame && (
                  <p>
                    <strong>{built.frame.name}</strong> {built.frame.summary}
                  </p>
                )}
                {built.frame && built.frame.fields.length > 0 && (
                  <ul className="preview-fields">
                    {built.frame.fields.map((f) => (
                      <li key={`${f.offset}-${f.name}`}>
                        {f.name}: {f.text}
                      </li>
                    ))}
                  </ul>
                )}
              </>
            )
          )}
          <div className="frames-bar">
            <button
              type="button"
              className="primary"
              disabled={!built || !session || problem !== null}
              title={session ? session.label : t.builderNoPort}
              onClick={send}
            >
              {t.builderSend}
            </button>
            <button
              type="button"
              disabled={!built || problem !== null}
              onClick={() => {
                if (!built) return;
                copy(built.hex).then(
                  () => setNote(t.builderCopied),
                  (e: unknown) => setNote(errorMessage(e)),
                );
              }}
            >
              {t.builderCopy}
            </button>
          </div>
          {!session && <p className="muted">{t.builderNoPort}</p>}
        </div>
      </div>
    </section>
  );
}
