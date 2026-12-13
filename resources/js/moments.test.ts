import { expect, test } from 'vitest';

import { nextMoment } from './moments';

test('each moment is later than the one before, however fast they come', () => {
    const moments = Array.from({ length: 50 }, nextMoment);

    expect(moments).toEqual([...new Set(moments)].toSorted((a, b) => a - b));
});
