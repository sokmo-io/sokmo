// @vitest-environment happy-dom
import { act, useState } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { notAPassword } from '@/lib/notAPassword';

import { PasswordInput } from './PasswordInput';

let root: Root;
const sent = vi.fn();

function Form() {
    const [value, setValue] = useState('quiet river');
    return (
        <form
            onSubmit={(event) => {
                event.preventDefault();
                sent(value);
            }}
        >
            <PasswordInput
                id="secret"
                name="password"
                value={value}
                onChange={(event) => setValue(event.target.value)}
            />
            <button type="submit">Sign in</button>
        </form>
    );
}

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
    act(() => root.render(<Form />));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
    sent.mockReset();
});

const field = () => document.querySelector('input')!;
const eye = () => document.querySelector<HTMLButtonElement>('button[aria-controls="secret"]')!;

it('shows the password and hides it again, without sending the form', () => {
    expect(field().type).toBe('password');
    expect(eye().getAttribute('aria-label')).toBe('Show password');

    act(() => eye().click());
    expect(field().type).toBe('text');
    expect(field().value).toBe('quiet river');
    expect(field().getAttribute('autocapitalize')).toBe('none');
    expect(eye().getAttribute('aria-label')).toBe('Hide password');

    act(() => eye().click());
    expect(field().type).toBe('password');
    expect(sent).not.toHaveBeenCalled();
});

it('hides the password when the form is sent', () => {
    act(() => eye().click());
    act(() => document.querySelector<HTMLButtonElement>('button[type="submit"]')!.click());
    expect(sent).toHaveBeenCalledWith('quiet river');
    expect(field().type).toBe('password');
});

it('keeps password managers away from a key, not from a password', () => {
    expect(document.querySelector('#secret')!.hasAttribute('data-1p-ignore')).toBe(false);
    act(() => root.render(<PasswordInput id="key" {...notAPassword} />));
    const key = document.querySelector('#key')!;
    for (const mark of Object.keys(notAPassword)) expect(key.hasAttribute(mark)).toBe(true);
});
