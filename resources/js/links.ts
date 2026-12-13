/** A link target the reader may render: an absolute http or https URL, or `null` for anything else, such as
 * `javascript:` or `data:` URLs a feed supplied. */
export function httpUrl(raw: string | null | undefined): string | null {
    if (!raw) return null;

    try {
        const url = new URL(raw);
        return url.protocol === 'http:' || url.protocol === 'https:' ? url.href : null;
    } catch {
        return null;
    }
}
