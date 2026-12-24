// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, expect, test, vi } from 'vite-plus/test';

import { AddressRow, ServerAddress } from './ServerAddress';

const root = document.createElement('div');
document.body.append(root);

async function show(node: React.ReactNode) {
    const writeText = vi.fn(() => Promise.resolve());
    vi.spyOn(navigator, 'clipboard', 'get').mockReturnValue({ writeText } as unknown as Clipboard);
    const app = createRoot(root);
    act(() => app.render(node));
    unmount = () => act(() => app.unmount());
    return writeText;
}
const press = (name: string) =>
    act(async () => {
        document.querySelector<HTMLElement>(`[aria-label="${name}"]`)!.click();
    });

let unmount = () => {};
afterEach(() => {
    unmount();
    vi.restoreAllMocks();
});

test('a click on the address copies it and does not open what is around it', async () => {
    const open = vi.fn();
    const copied = await show(
        <div onClick={open}>
            <ServerAddress ip="203.0.113.10" />
        </div>,
    );
    await press('Copy the IP address 203.0.113.10');
    expect(copied).toHaveBeenCalledExactlyOnceWith('203.0.113.10');
    expect(open).not.toHaveBeenCalled();
    expect(document.querySelector('button')!.title).toBe('Copied');
});

test.each(['0.0.0.0', ''])('a server that is not connected yet has no address to copy (%j)', async (ip) => {
    await show(<ServerAddress ip={ip} />);
    expect(document.querySelector('button')).toBeNull();
});

test('the menu of a server also copies the command to sign in, with its port', async () => {
    const copied = await show(<AddressRow ip="203.0.113.10" sshPort={2222} />);
    await press('Copy the SSH command');
    expect(copied).toHaveBeenCalledExactlyOnceWith('ssh root@203.0.113.10 -p 2222');
});
