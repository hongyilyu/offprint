import type { HttpResponse } from '@inertiajs/core';

/** Leave the page when a plain HTTP request's answer says to, as an Inertia visit would: a 409 naming the page to
 * load instead, after a release or for a tab showing another account, or a 401 once the session has ended. It
 * says whether it left. */
export function leavesPage(response: HttpResponse): boolean {
    const location = response.headers['x-inertia-location'];
    if (response.status === 409 && location) {
        window.location.href = location;
        return true;
    }
    if (response.status === 401) {
        window.location.href = '/app/login';
        return true;
    }

    return false;
}
