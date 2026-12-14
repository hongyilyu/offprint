/** A page inside the app to return to after signing in, or undefined for a value that isn't one. `base` is
 * the path the app lives under, and the page is given without it.
 *
 * Signing in loads the address as a new page, so the value is read as a browser reads an address. A browser
 * takes `..` out of a path in more spellings than can be listed (`%2e`, a backslash, a tab in the middle), so
 * its own parser says where the value leads, and a value that leads out of the app is refused. */
export function returnPath(value: unknown, base: string): string | undefined {
    if (typeof value !== 'string' || !value.startsWith('/')) return undefined;
    const { pathname, search, hash } = new URL(`${base}${value}`, 'http://offprint.invalid');
    if (!pathname.startsWith(`${base}/`)) return undefined;
    const page = pathname.slice(base.length);

    return /^\/(\/|login)/.test(page) ? undefined : `${page}${search}${hash}`;
}
