interface MediaRegistration {
  id: string;
  stop: () => void;
}

let activeMedia: MediaRegistration | null = null;

/**
 * Lightweight singleton media coordinator.
 * Ensures only one audio clip or <video> plays across the entire site at once.
 */
export function claimMedia(id: string, stopFn: () => void): void {
  if (activeMedia && activeMedia.id !== id) {
    const previous = activeMedia;
    activeMedia = null;
    try {
      previous.stop();
    } catch {
      /* ignore teardown error from previous media owner */
    }
  }
  activeMedia = { id, stop: stopFn };
}

export function releaseMedia(id: string): void {
  if (activeMedia && activeMedia.id === id) {
    activeMedia = null;
  }
}

export function stopAllMedia(): void {
  if (!activeMedia) return;
  const previous = activeMedia;
  activeMedia = null;
  try {
    previous.stop();
  } catch {
    /* ignore teardown error */
  }
}
