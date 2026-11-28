import { useCallback, useEffect, useState } from "react";
import { api, type VoiceStatus, type Whisper } from "../lib/api";
import { VOICE_CHANGED } from "../lib/voiceSetup";

/** The voice model on Windows and Linux (`null` on a Mac and until it is known). It is read again every second while
 * it downloads, and when the model changes anywhere (VOICE_CHANGED). */
export function useWhisper(): { whisper: Whisper | null; status: VoiceStatus | null; refresh: () => void } {
  const [status, setStatus] = useState<VoiceStatus | null>(null);
  const refresh = useCallback(() => {
    api.voiceStatus().then(setStatus, () => {});
  }, []);
  useEffect(refresh, [refresh]);
  useEffect(() => {
    window.addEventListener(VOICE_CHANGED, refresh);
    return () => window.removeEventListener(VOICE_CHANGED, refresh);
  }, [refresh]);
  const downloading = status?.whisper?.state === "downloading";
  useEffect(() => {
    if (!downloading) return;
    const t = setInterval(refresh, 1000);
    return () => clearInterval(t);
  }, [downloading, refresh]);
  return { whisper: status?.whisper ?? null, status, refresh };
}
