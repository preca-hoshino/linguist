import { useCallback, useEffect, useRef, useState } from "react";
import { toast } from "sonner";
import { useAuth } from "@/context/auth-provider";
import type {
  InspectorFieldMessage,
  JsonObject,
  JsonValue,
  ScriptDraftItem,
  ScriptItem,
  ScriptScope,
} from "@/features/catalog/types";
import { catalogErrorMessage } from "@/features/catalog/api";
import { inspectorEvent, inspectorInit, inspectorRender } from "./api";
import { setConfigPath } from "./path-utils";
import type {
  InspectorEntityDraft,
  InspectorExecutionResult,
  UiModal,
  UiToast,
  UiTree,
} from "./types";

function showInspectorToasts(toasts?: UiToast[]) {
  if (!toasts || toasts.length === 0) return;
  for (const item of toasts) {
    if (!item.message) continue;
    switch (item.tone) {
      case "success":
        toast.success(item.message);
        break;
      case "warning":
        toast.warning(item.message);
        break;
      case "danger":
        toast.error(item.message);
        break;
      case "info":
        toast.info(item.message);
        break;
      default:
        toast(item.message);
        break;
    }
  }
}

function toScriptPayload(script: ScriptDraftItem, configOverride?: JsonObject): ScriptItem {
  return {
    id: script.id,
    slug: script.slug,
    name: script.name,
    enabled: script.enabled,
    code: script.code,
    config: configOverride ?? script.config ?? {},
    configVersion: script.configVersion ?? 1,
    ...(script.secretValues ? { secretValues: script.secretValues } : {}),
    ...(script.secretKeys ? { secretKeys: script.secretKeys } : {}),
  };
}

export interface UseScriptInspectorOptions {
  scope: ScriptScope;
  entityId?: string;
  entityDraft?: InspectorEntityDraft;
  script: ScriptDraftItem;
  mode: "create" | "edit" | "preview";
  enabled?: boolean;
  onUpdateScript: (patch: Partial<ScriptDraftItem>) => void;
}

export interface UseScriptInspectorState {
  tree: UiTree | null;
  uiState: JsonObject;
  activeTabs: Record<string, string>;
  loading: boolean;
  busyControlId: string | null;
  errors: InspectorFieldMessage[];
  warnings: InspectorFieldMessage[];
  runtimeError: string | null;
  modal: UiModal | null;
  closeModal: () => void;
  refresh: () => Promise<void>;
  reset: () => Promise<void>;
  validate: () => Promise<InspectorExecutionResult | null>;
  updateConfigLocal: (key: string, nextValue: JsonValue) => void;
  dispatchChange: (
    key: string,
    oldValue: JsonValue,
    newValue: JsonValue,
    configOverride?: JsonObject,
  ) => Promise<void>;
  dispatchTabChange: (tabId: string, bindKey: string | undefined, prevTab: string, nextTab: string) => Promise<void>;
  dispatchClick: (controlId: string) => Promise<void>;
  updateSecret: (key: string, nextValue: string | null, reactive?: boolean, hadValue?: boolean) => void;
  replaceConfig: (nextConfig: JsonObject) => Promise<void>;
}

export function useScriptInspector({
  scope,
  entityId,
  entityDraft,
  script,
  mode,
  enabled = true,
  onUpdateScript,
}: UseScriptInspectorOptions): UseScriptInspectorState {
  const { csrfToken } = useAuth();
  const [tree, setTree] = useState<UiTree | null>(null);
  const [uiState, setUiState] = useState<JsonObject>({});
  const [activeTabs, setActiveTabs] = useState<Record<string, string>>({});
  const [loading, setLoading] = useState(false);
  const [busyControlId, setBusyControlId] = useState<string | null>(null);
  const [errors, setErrors] = useState<InspectorFieldMessage[]>([]);
  const [warnings, setWarnings] = useState<InspectorFieldMessage[]>([]);
  const [runtimeError, setRuntimeError] = useState<string | null>(null);
  const [modal, setModal] = useState<UiModal | null>(null);

  const seqRef = useRef(0);
  const abortRef = useRef<AbortController | null>(null);
  const scriptRef = useRef(script);
  scriptRef.current = script;
  const uiStateRef = useRef(uiState);
  uiStateRef.current = uiState;
  const activeTabsRef = useRef(activeTabs);
  activeTabsRef.current = activeTabs;
  const entityDraftRef = useRef(entityDraft);
  entityDraftRef.current = entityDraft;
  const onUpdateRef = useRef(onUpdateScript);
  onUpdateRef.current = onUpdateScript;

  const applyResult = useCallback((res: InspectorExecutionResult, syncConfig: boolean) => {
    setTree(res.tree);
    setUiState(res.uiState);
    setActiveTabs(res.activeTabs);
    setErrors(res.errors ?? []);
    setWarnings(res.warnings ?? []);
    setRuntimeError(null);
    if (res.modal) {
      setModal(res.modal);
    }
    showInspectorToasts(res.toasts);
    if (syncConfig) {
      const cur = scriptRef.current;
      const curConfigJson = JSON.stringify(cur.config ?? {});
      const nextConfigJson = JSON.stringify(res.config);
      const nextVer = res.configVersion;
      const hasInspector = res.tree.groups.length > 0;
      if (
        curConfigJson !== nextConfigJson ||
        (cur.configVersion ?? 1) !== nextVer ||
        cur.hasInspector !== hasInspector
      ) {
        onUpdateRef.current({
          config: res.config,
          configVersion: nextVer,
          hasInspector,
        });
      }
    }
  }, []);

  const beginRequest = useCallback(() => {
    abortRef.current?.abort();
    const controller = new AbortController();
    abortRef.current = controller;
    seqRef.current += 1;
    return { seq: seqRef.current, signal: controller.signal };
  }, []);

  const runInit = useCallback(async () => {
    if (!enabled) return;
    const { seq, signal } = beginRequest();
    setLoading(true);
    setRuntimeError(null);
    try {
      const res = await inspectorInit(
        {
          scope,
          entityId: entityId || undefined,
          entityDraft: entityDraftRef.current,
          script: toScriptPayload(scriptRef.current),
          uiState: {},
          activeTabs: {},
          mode,
        },
        csrfToken,
        signal,
      );
      if (seq !== seqRef.current || signal.aborted) return;
      applyResult(res, true);
    } catch (err) {
      if (signal.aborted || seq !== seqRef.current) return;
      setRuntimeError(catalogErrorMessage(err));
    } finally {
      if (seq === seqRef.current) {
        setLoading(false);
      }
    }
  }, [applyResult, beginRequest, csrfToken, enabled, entityId, mode, scope]);

  // Initialize on mount or when target script identity changes.
  useEffect(() => {
    if (!enabled) {
      setTree(null);
      setRuntimeError(null);
      return;
    }
    void runInit();
    return () => {
      abortRef.current?.abort();
    };
  }, [enabled, script.clientKey, script.id, scope, entityId, runInit]);

  const refresh = useCallback(async () => {
    if (!enabled) return;
    const { seq, signal } = beginRequest();
    setLoading(true);
    setRuntimeError(null);
    try {
      const res = await inspectorRender(
        {
          scope,
          entityId: entityId || undefined,
          entityDraft: entityDraftRef.current,
          script: toScriptPayload(scriptRef.current),
          uiState: uiStateRef.current,
          activeTabs: activeTabsRef.current,
          mode,
        },
        csrfToken,
        signal,
      );
      if (seq !== seqRef.current || signal.aborted) return;
      applyResult(res, true);
    } catch (err) {
      if (signal.aborted || seq !== seqRef.current) return;
      setRuntimeError(catalogErrorMessage(err));
    } finally {
      if (seq === seqRef.current) {
        setLoading(false);
      }
    }
  }, [applyResult, beginRequest, csrfToken, enabled, entityId, mode, scope]);

  const updateConfigLocal = useCallback((key: string, nextValue: JsonValue) => {
    const nextConfig = setConfigPath(scriptRef.current.config, key, nextValue);
    onUpdateRef.current({ config: nextConfig });
  }, []);

  const dispatchChange = useCallback(
    async (
      key: string,
      oldValue: JsonValue,
      newValue: JsonValue,
      configOverride?: JsonObject,
    ) => {
      if (!enabled) return;
      const { seq, signal } = beginRequest();
      setBusyControlId(key);
      try {
        const res = await inspectorEvent(
          {
            scope,
            entityId: entityId || undefined,
            entityDraft: entityDraftRef.current,
            script: toScriptPayload(scriptRef.current, configOverride),
            uiState: uiStateRef.current,
            activeTabs: activeTabsRef.current,
            mode,
            kind: "change",
            key,
            oldValue,
            newValue,
          },
          csrfToken,
          signal,
        );
        if (seq !== seqRef.current || signal.aborted) return;
        applyResult(res, true);
      } catch (err) {
        if (signal.aborted || seq !== seqRef.current) return;
        const msg = catalogErrorMessage(err);
        setRuntimeError(msg);
        toast.error(msg);
      } finally {
        if (seq === seqRef.current) {
          setBusyControlId(null);
        }
      }
    },
    [applyResult, beginRequest, csrfToken, enabled, entityId, mode, scope],
  );

  const dispatchTabChange = useCallback(
    async (
      tabId: string,
      bindKey: string | undefined,
      prevTab: string,
      nextTab: string,
    ) => {
      if (prevTab === nextTab) return;
      if (!bindKey) {
        setActiveTabs((prev) => ({ ...prev, [tabId]: nextTab }));
      }
      const eventKey = bindKey ?? `__tab:${tabId}`;
      await dispatchChange(eventKey, prevTab, nextTab);
    },
    [dispatchChange],
  );

  const dispatchClick = useCallback(
    async (controlId: string) => {
      if (!enabled) return;
      const { seq, signal } = beginRequest();
      setBusyControlId(controlId);
      try {
        const res = await inspectorEvent(
          {
            scope,
            entityId: entityId || undefined,
            entityDraft: entityDraftRef.current,
            script: toScriptPayload(scriptRef.current),
            uiState: uiStateRef.current,
            activeTabs: activeTabsRef.current,
            mode,
            kind: "click",
            controlId,
          },
          csrfToken,
          signal,
        );
        if (seq !== seqRef.current || signal.aborted) return;
        applyResult(res, true);
      } catch (err) {
        if (signal.aborted || seq !== seqRef.current) return;
        const msg = catalogErrorMessage(err);
        setRuntimeError(msg);
        toast.error(msg);
      } finally {
        if (seq === seqRef.current) {
          setBusyControlId(null);
        }
      }
    },
    [applyResult, beginRequest, csrfToken, enabled, entityId, mode, scope],
  );

  const reset = useCallback(async () => {
    if (!enabled) return;
    const { seq, signal } = beginRequest();
    setLoading(true);
    try {
      const res = await inspectorEvent(
        {
          scope,
          entityId: entityId || undefined,
          entityDraft: entityDraftRef.current,
          script: toScriptPayload(scriptRef.current),
          uiState: uiStateRef.current,
          activeTabs: activeTabsRef.current,
          mode,
          kind: "reset",
        },
        csrfToken,
        signal,
      );
      if (seq !== seqRef.current || signal.aborted) return;
      applyResult(res, true);
    } catch (err) {
      if (signal.aborted || seq !== seqRef.current) return;
      const msg = catalogErrorMessage(err);
      setRuntimeError(msg);
      toast.error(msg);
    } finally {
      if (seq === seqRef.current) {
        setLoading(false);
      }
    }
  }, [applyResult, beginRequest, csrfToken, enabled, entityId, mode, scope]);

  const validate = useCallback(async (): Promise<InspectorExecutionResult | null> => {
    if (!enabled) return null;
    const { seq, signal } = beginRequest();
    setLoading(true);
    try {
      const res = await inspectorEvent(
        {
          scope,
          entityId: entityId || undefined,
          entityDraft: entityDraftRef.current,
          script: toScriptPayload(scriptRef.current),
          uiState: uiStateRef.current,
          activeTabs: activeTabsRef.current,
          mode,
          kind: "validate",
        },
        csrfToken,
        signal,
      );
      if (seq !== seqRef.current || signal.aborted) return null;
      applyResult(res, true);
      return res;
    } catch (err) {
      if (signal.aborted || seq !== seqRef.current) return null;
      const msg = catalogErrorMessage(err);
      setRuntimeError(msg);
      toast.error(msg);
      return null;
    } finally {
      if (seq === seqRef.current) {
        setLoading(false);
      }
    }
  }, [applyResult, beginRequest, csrfToken, enabled, entityId, mode, scope]);

  const updateSecret = useCallback(
    (key: string, nextValue: string | null, reactive = false, hadValue = false) => {
      const cur = scriptRef.current;
      const nextSecretValues: Record<string, string | null> = {
        ...(cur.secretValues ?? {}),
        [key]: nextValue,
      };
      const nextSecretKeys = new Set(cur.secretKeys ?? []);
      if (nextValue && nextValue.length > 0) {
        nextSecretKeys.add(key);
      } else {
        nextSecretKeys.delete(key);
      }
      onUpdateRef.current({
        secretValues: nextSecretValues,
        secretKeys: Array.from(nextSecretKeys),
      });
      if (reactive) {
        // Never transmit plaintext secrets inside event change payloads; pass boolean presence only.
        const hasNow = Boolean(nextValue && nextValue.length > 0);
        void dispatchChange(key, hadValue, hasNow);
      }
    },
    [dispatchChange],
  );

  const replaceConfig = useCallback(
    async (nextConfig: JsonObject) => {
      onUpdateRef.current({ config: nextConfig });
      if (!enabled) return;
      const { seq, signal } = beginRequest();
      setLoading(true);
      try {
        const res = await inspectorRender(
          {
            scope,
            entityId: entityId || undefined,
            entityDraft: entityDraftRef.current,
            script: toScriptPayload(scriptRef.current, nextConfig),
            uiState: uiStateRef.current,
            activeTabs: activeTabsRef.current,
            mode,
          },
          csrfToken,
          signal,
        );
        if (seq !== seqRef.current || signal.aborted) return;
        applyResult(res, true);
      } catch (err) {
        if (signal.aborted || seq !== seqRef.current) return;
        const msg = catalogErrorMessage(err);
        setRuntimeError(msg);
        toast.error(msg);
      } finally {
        if (seq === seqRef.current) {
          setLoading(false);
        }
      }
    },
    [applyResult, beginRequest, csrfToken, enabled, entityId, mode, scope],
  );

  const closeModal = useCallback(() => {
    setModal(null);
  }, []);

  return {
    tree,
    uiState,
    activeTabs,
    loading,
    busyControlId,
    errors,
    warnings,
    runtimeError,
    modal,
    closeModal,
    refresh,
    reset,
    validate,
    updateConfigLocal,
    dispatchChange,
    dispatchTabChange,
    dispatchClick,
    updateSecret,
    replaceConfig,
  };
}
