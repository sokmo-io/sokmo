import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it } from 'vite-plus/test';

import { DnsRecordFields } from './DnsRecordFields';

const shown = (name: string) =>
    renderToStaticMarkup(<DnsRecordFields record={{ type: 'A', name, value: '203.0.113.8' }} />);

it('puts a short record on one line, and a long one below each other, where it has the whole width', () => {
    expect(shown('shop.example.com')).toContain('@2xl:flex-row');
    const long = shown(`${'bookings'.repeat(7)}.example.com`);
    expect(long).not.toContain('@2xl:');
    expect(long).toContain('203.0.113.8');
});
