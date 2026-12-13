/** A link target the reader may render: an absolute http or https URL, or `null` for anything else, such as
 * `javascript:` or `data:` URLs a feed supplied. */
export function httpUrl(raw: string | null | undefined): string | null {
    return absoluteUrl(raw, ['http:', 'https:']);
}

/** A link an article's body may keep: an absolute http, https or mailto URL, or `null`. */
export function bodyLinkUrl(raw: string | null | undefined): string | null {
    return absoluteUrl(raw, ['http:', 'https:', 'mailto:']);
}

function absoluteUrl(raw: string | null | undefined, protocols: string[]): string | null {
    if (!raw) return null;

    try {
        const url = new URL(raw);
        return protocols.includes(url.protocol) ? url.href : null;
    } catch {
        return null;
    }
}
