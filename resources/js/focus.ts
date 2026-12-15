export const ARTICLES_ID = 'articles';

/** Put the keyboard and a screen reader where the page's content is. */
export function focusArticles() {
    document.getElementById(ARTICLES_ID)?.focus();
}
