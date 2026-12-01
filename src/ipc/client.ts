import { Channel, invoke } from "@tauri-apps/api/core";
import type { StreamEvent } from "./types";

declare global {
  interface Window {
    __TAURI_INTERNALS__?: unknown;
  }
}

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && Boolean(window.__TAURI_INTERNALS__);
}

export async function ipcInvoke<T = unknown>(
  command: string,
  args?: Record<string, unknown>,
): Promise<T> {
  if (!isTauriRuntime()) {
    throw new Error(`Tauri 运行时未就绪（请在桌面客户端中调用 ${command}）`);
  }
  return invoke<T>(command, args);
}

let activeStreamListener: ((events: StreamEvent[]) => void) | null = null;
let streamChannelRegistered = false;

export async function subscribeStream(
  onBatch: (events: StreamEvent[]) => void,
): Promise<() => void> {
  if (!isTauriRuntime()) return () => {};
  activeStreamListener = onBatch;
  if (!streamChannelRegistered) {
    streamChannelRegistered = true;
    const channel = new Channel<StreamEvent[]>();
    channel.onmessage = (events) => {
      if (Array.isArray(events) && events.length > 0 && activeStreamListener) {
        activeStreamListener(events);
      }
    };
    try {
      await invoke("subscribe_stream", { channel });
    } catch (e) {
      streamChannelRegistered = false;
      throw e;
    }
  }
  return () => {
    if (activeStreamListener === onBatch) {
      activeStreamListener = null;
    }
  };
}
