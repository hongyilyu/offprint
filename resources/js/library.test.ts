import { expect, test } from 'vitest';

import { folderNamed } from './library';

test('a typed folder name means the folder of that name, in another case or accent only when none matches exactly', () => {
    expect(folderNamed(['Tech', 'tech'], ' tech ')).toBe('tech');
    expect(folderNamed(['Tech'], 'tech')).toBe('Tech');
    expect(folderNamed(['Café'], 'cafe')).toBe('Café');
    expect(folderNamed(['Tech'], 'Cooking')).toBe('Cooking');
    expect(folderNamed(['Tech'], '  ')).toBeNull();
});
