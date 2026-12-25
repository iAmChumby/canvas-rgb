// One way for the site's copy buttons to copy and report whether the browser took the text
// (#926). The Clipboard API is tried first; the old execCommand fallback reports refusal by
// returning false, which is checked here rather than assumed.

/**
 * Copies `text` and resolves true only when the browser reports that the write succeeded.
 * @param {string} text
 * @returns {Promise<boolean>}
 */
export async function copyText(text) {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    // The clipboard is not always there: fall back to the old way.
  }
  const area = document.createElement("textarea");
  area.value = text;
  area.setAttribute("readonly", "");
  area.style.position = "fixed";
  area.style.opacity = "0";
  document.body.appendChild(area);
  area.select();
  try {
    return document.execCommand("copy") === true;
  } catch {
    return false;
  } finally {
    document.body.removeChild(area);
  }
}

/**
 * Reads a docs page's Markdown twin. A 404 or another failed answer is a failure, never the
 * error body to copy.
 * @param {string} url
 * @param {typeof fetch} [fetchImpl]
 * @returns {Promise<string>}
 */
export async function fetchMarkdown(url, fetchImpl = fetch) {
  const response = await fetchImpl(url);
  if (!response.ok) throw new Error(`HTTP ${response.status}`);
  return response.text();
}
