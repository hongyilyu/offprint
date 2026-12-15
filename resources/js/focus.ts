export const ARTICLES_ID = 'articles';

/** Put the keyboard and a screen reader where the page's content is: after following a link in the sidebar,
 * or once a dialog's write has opened another page. */
export function focusArticles() {
    document.getElementById(ARTICLES_ID)?.focus();
}
