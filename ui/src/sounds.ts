import { useEffect, useRef } from "react";
import { engineInfo } from "./format";
import type { UiState } from "./types";

const key = "duru.connectionSounds";
export function soundsEnabled() {
  try { return localStorage.getItem(key) !== "off"; }
  catch { return true; }
}
export function saveSounds(enabled: boolean) {
  localStorage.setItem(key, enabled ? "on" : "off");
}

// Android plays these assets in VpnService, including with a suspended WebView.
export function useConnectionSounds(data: UiState | null) {
  const previous = useRef<boolean | null>(null);
  useEffect(() => {
    if (!data || data.mobile) return;
    const { ready, active } = engineInfo(data);
    if (active && !ready) {
      previous.current ??= false;
      return;
    }
    const before = previous.current;
    previous.current = ready;
    if (before == null || before === ready || !soundsEnabled()) return;
    const cue = new Audio(ready ? "/sounds/connect.wav" : "/sounds/disconnect.wav");
    void cue.play().catch(() => { /* Desktop autoplay policy or muted audio. */ });
  }, [data]);
}
