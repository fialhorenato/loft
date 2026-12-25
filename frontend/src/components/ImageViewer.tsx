import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { ChevronLeft, ChevronRight, ImageOff, X } from "lucide-react";
import { useDialogKeys } from "./Dialog";
import { stepPreview } from "../lib/previews";

export type ViewerImage = { src: string; caption: string };

/**
 * Images full screen, one at a time: Esc, the close button or a tap beside the image closes it, and with several the
 * arrows (buttons or keys) flip through them. On document.body, so no transformed ancestor traps its fixed overlay.
 */
export function ImageViewer({ images, start = 0, onClose }: { images: ViewerImage[]; start?: number; onClose: () => void }) {
  const box = useRef<HTMLDivElement>(null);
  useDialogKeys(box, onClose);
  const [at, setAt] = useState(start);
  const [broken, setBroken] = useState<string | null>(null);
  const n = images.length;
  const img = images[Math.min(at, n - 1)];

  useEffect(() => {
    if (n < 2) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
        e.preventDefault();
        setAt((i) => stepPreview(i, e.key === "ArrowLeft" ? -1 : 1, n));
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [n]);

  if (!img) return null;
  const flip = (by: number) => setAt((i) => stepPreview(i, by, n));
  return createPortal(
    <div ref={box} tabIndex={-1} role="dialog" aria-modal="true" aria-label={img.caption} className="fixed inset-0 z-[60] flex flex-col bg-black/95 outline-none backdrop-blur-sm">
      <div className="flex items-center gap-3 px-4 py-3">
        <span className="min-w-0 flex-1 truncate text-[13px] text-fg-2">
          {img.caption}
          {n > 1 && <span className="ml-2 font-mono text-[11px] text-fg-3">{at + 1} / {n}</span>}
        </span>
        <button className="grid size-8 shrink-0 place-items-center rounded-full bg-white/10 text-fg-2 hover:text-fg" onClick={onClose} aria-label="Close" title="Close (Esc)">
          <X className="size-4" />
        </button>
      </div>
      <div className="relative flex min-h-0 flex-1 items-center justify-center px-4 pb-4" onClick={(e) => e.target === e.currentTarget && onClose()}>
        {broken === img.src ? (
          <div className="flex flex-col items-center gap-2 text-[13px] text-fg-3">
            <ImageOff className="size-6" /> This image is no longer available
          </div>
        ) : (
          <img key={img.src} src={img.src} alt={img.caption} onError={() => setBroken(img.src)} className="max-h-full max-w-full animate-rise rounded-lg object-contain" />
        )}
        {n > 1 && (
          <>
            <button className="absolute left-3 grid size-10 place-items-center rounded-full bg-black/60 text-fg-2 hover:text-fg" onClick={() => flip(-1)} aria-label="Previous image">
              <ChevronLeft className="size-5" />
            </button>
            <button className="absolute right-3 grid size-10 place-items-center rounded-full bg-black/60 text-fg-2 hover:text-fg" onClick={() => flip(1)} aria-label="Next image">
              <ChevronRight className="size-5" />
            </button>
          </>
        )}
      </div>
    </div>,
    document.body,
  );
}
