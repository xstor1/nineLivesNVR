/** Browsers offer the clipboard only over HTTPS, and most installations are opened by a plain address at home. */
export async function copyText(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    const field = document.createElement("textarea");
    field.value = text;
    field.style.cssText = "position:fixed;opacity:0";
    document.body.append(field);
    field.select();
    // Outdated, but the only way that works there.
    const done = document.execCommand("copy");
    field.remove();
    return done;
  }
}
