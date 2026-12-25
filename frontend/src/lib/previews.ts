/**
 * Preview images on a grill question: one for the question and one per option, each an upload's name. The viewer
 * shows a question's previews in order, the question's first, so the user can flip between variants.
 */
export type Previewed = { preview?: string | null; options?: string[]; option_previews?: (string | null)[] };

/** One image in the viewer and what it shows. `option` is the option's label, or null for the question's own. */
export type PreviewItem = { file: string; option: string | null };

/** The preview of option `i`, if it has one. Older Loft versions send no `option_previews`. */
export function optionPreview(q: Previewed, i: number): string | null {
  return q.option_previews?.[i] || null;
}

/** Every preview of the question, the question's first, then the options' in their order. */
export function previewItems(q: Previewed): PreviewItem[] {
  const out: PreviewItem[] = q.preview ? [{ file: q.preview, option: null }] : [];
  (q.options ?? []).forEach((o, i) => {
    const file = optionPreview(q, i);
    if (file) out.push({ file, option: o });
  });
  return out;
}

/** The index after moving `by` from `at` among `n` images, wrapping around. */
export function stepPreview(at: number, by: number, n: number): number {
  return n > 0 ? (((at + by) % n) + n) % n : 0;
}
