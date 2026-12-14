import { screen, within } from '@testing-library/react';

/** What the app's tests look for on the page drawn from the stand-in server's seeded account. */

export const PLANNER = 'Why the planner ignored your partial index';
export const RYE = 'Week 41: a rye that finally rose';
export const EXPLAIN = 'Reading EXPLAIN output without guessing';
export const BOB = { id: 2, name: 'Bob', email: 'bob@example.org' };

export const star = (title = PLANNER) => screen.findByRole('button', { name: `Star: ${title}` });
export const starred = async (title = PLANNER) => (await star(title)).getAttribute('aria-pressed') === 'true';
export const sidebar = () => within(screen.getByRole('navigation', { name: 'Feeds' }));
export const heading = (name: string) => screen.findByRole('heading', { level: 1, name });
export const dialog = async (name: string) => within(await screen.findByRole('dialog', { name }));
export const unavailable = (name: string) =>
    screen.getByRole('button', { name }).getAttribute('aria-disabled') === 'true';
