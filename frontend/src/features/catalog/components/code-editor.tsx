import { useEffect, useRef } from "react";
import { editor, KeyCode, KeyMod } from "monaco-editor/editor/editor.api.js";
import EditorWorker from "monaco-editor/editor/editor.worker.js?worker";
import JsonWorker from "monaco-editor/language/json/json.worker.js?worker";
import TsWorker from "monaco-editor/languages/features/typescript/ts.worker.js?worker";
import "monaco-editor/languages/definitions/typescript/register.js";
import "monaco-editor/languages/definitions/javascript/register.js";
import {
  javascriptDefaults,
  ModuleKind,
  ScriptTarget,
  typescriptDefaults,
} from "monaco-editor/languages/features/typescript/register.js";
import "monaco-editor/language/json/monaco.contribution.js";
import "monaco-editor/features/contextmenu/register.js";
import "monaco-editor/features/find/register.js";
import linguistDts from "../../../../../linguist.d.ts?raw";
import { usePreferences } from "@/context/preferences-provider";
import { useTheme } from "@/context/theme-provider";

self.MonacoEnvironment = {
  getWorker: (_id, label) => {
    if (label === "json") return new JsonWorker();
    if (label === "typescript" || label === "javascript") return new TsWorker();
    return new EditorWorker();
  },
};

let dtsRegistered = false;
function ensureLinguistTypes() {
  if (dtsRegistered) return;
  dtsRegistered = true;
  const compilerOpts = {
    target: ScriptTarget.ES2020,
    module: ModuleKind.ESNext,
    allowNonTsExtensions: true,
    strict: false,
  };
  typescriptDefaults.setCompilerOptions(compilerOpts);
  javascriptDefaults.setCompilerOptions({ ...compilerOpts, allowJs: true, checkJs: false });
  typescriptDefaults.addExtraLib(linguistDts, "ts:linguist.d.ts");
  javascriptDefaults.addExtraLib(linguistDts, "ts:linguist.d.ts");
}

interface CodeEditorProps {
  label: string;
  language: "typescript" | "javascript" | "json";
  value: string;
  modelKey?: string;
  readOnly?: boolean;
  onChange?: (value: string) => void;
  onSaveShortcut?: () => void;
  className?: string;
}

export default function CodeEditor({
  label,
  language,
  value,
  modelKey = "__default__",
  readOnly = false,
  onChange,
  onSaveShortcut,
  className = "h-full min-h-[260px] w-full",
}: CodeEditorProps) {
  const { resolvedTheme } = useTheme();
  const { preferences } = usePreferences();
  const container = useRef<HTMLDivElement>(null);
  const instanceRef = useRef<editor.IStandaloneCodeEditor | null>(null);
  const overflowNodeRef = useRef<HTMLDivElement | null>(null);
  const modelsRef = useRef<Map<string, editor.ITextModel>>(new Map());
  const activeKeyRef = useRef(modelKey);
  activeKeyRef.current = modelKey;
  const onChangeRef = useRef(onChange);
  onChangeRef.current = onChange;
  const onSaveShortcutRef = useRef(onSaveShortcut);
  onSaveShortcutRef.current = onSaveShortcut;
  const initialValueRef = useRef(value);
  initialValueRef.current = value;

  useEffect(() => {
    if (!container.current) return;
    ensureLinguistTypes();
    const modelsMap = modelsRef.current;
    const initialModel = editor.createModel(initialValueRef.current, language);
    modelsMap.set(activeKeyRef.current, initialModel);

    const overflowNode = document.createElement("div");
    overflowNode.className = `monaco-editor monaco-editor-overflow-root ${resolvedTheme === "dark" ? "vs-dark" : "vs"}`;
    document.body.appendChild(overflowNode);
    overflowNodeRef.current = overflowNode;

    const instance = editor.create(container.current, {
      model: initialModel,
      ariaLabel: label,
      theme: resolvedTheme === "dark" ? "vs-dark" : "vs",
      readOnly,
      domReadOnly: readOnly,
      tabFocusMode: false,
      automaticLayout: true,
      fixedOverflowWidgets: true,
      overflowWidgetsDomNode: overflowNode,
      fontSize: preferences.editorFontSize,
      wordWrap: preferences.editorWordWrap ? "on" : "off",
      minimap: { enabled: preferences.editorMinimap },
      scrollBeyondLastLine: false,
      folding: true,
      lineNumbersMinChars: 3,
      renderLineHighlight: readOnly ? "none" : "line",
      renderValidationDecorations: readOnly ? "off" : "on",
      padding: { top: 10, bottom: 10 },
    });
    instanceRef.current = instance;

    instance.addCommand(KeyMod.CtrlCmd | KeyCode.KeyS, () => {
      onSaveShortcutRef.current?.();
    });

    const sub = instance.onDidChangeModelContent(() => {
      const currentModel = instance.getModel();
      if (currentModel && onChangeRef.current) {
        onChangeRef.current(currentModel.getValue());
      }
    });

    return () => {
      sub.dispose();
      instance.dispose();
      for (const m of modelsMap.values()) {
        m.dispose();
      }
      modelsMap.clear();
      overflowNode.remove();
      overflowNodeRef.current = null;
      instanceRef.current = null;
    };
  }, [language, readOnly]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    const instance = instanceRef.current;
    if (!instance) return;
    let targetModel = modelsRef.current.get(modelKey);
    if (!targetModel) {
      targetModel = editor.createModel(value, language);
      modelsRef.current.set(modelKey, targetModel);
    } else {
      if (targetModel.getLanguageId() !== language) {
        editor.setModelLanguage(targetModel, language);
      }
      if (targetModel.getValue() !== value) {
        targetModel.setValue(value);
      }
    }
    if (instance.getModel() !== targetModel) {
      instance.setModel(targetModel);
    }
  }, [modelKey, language, value]);

  useEffect(() => {
    instanceRef.current?.updateOptions({ ariaLabel: label });
  }, [label]);

  useEffect(() => {
    const theme = resolvedTheme === "dark" ? "vs-dark" : "vs";
    editor.setTheme(theme);
    if (overflowNodeRef.current) {
      overflowNodeRef.current.className = `monaco-editor monaco-editor-overflow-root ${theme}`;
    }
  }, [resolvedTheme]);

  useEffect(() => {
    instanceRef.current?.updateOptions({
      fontSize: preferences.editorFontSize,
      wordWrap: preferences.editorWordWrap ? "on" : "off",
      minimap: { enabled: preferences.editorMinimap },
    });
  }, [preferences.editorFontSize, preferences.editorWordWrap, preferences.editorMinimap]);

  useEffect(() => {
    const model = modelsRef.current.get(modelKey);
    if (model && model.getValue() !== value) {
      model.setValue(value);
    }
  }, [modelKey, value]);

  return (
    <div
      ref={container}
      className={`overflow-hidden rounded-md border bg-background ${className}`}
    />
  );
}
