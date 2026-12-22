// @vitest-environment happy-dom
import { act, useRef, useState } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { Choice } from '@/components/Field';

import { useFocusFirstError } from './useFocusFirstError';

let root: Root;

function Form() {
    const form = useRef<HTMLFormElement>(null);
    const [errors, setErrors] = useState<{ size?: string }>({});
    const focusError = useFocusFirstError(form, errors);
    return (
        <form ref={form}>
            <Choice
                legend="Size"
                name="size"
                value="large"
                options={[
                    { value: 'small', label: 'Small' },
                    { value: 'large', label: 'Large' },
                ]}
                onChange={() => {}}
                error={errors.size}
            />
            <button
                type="button"
                onClick={() => {
                    focusError();
                    setErrors({ size: 'Pick a smaller size.' });
                }}
            >
                Save
            </button>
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
});

it('focuses the chosen option of a group with an error, and the group names the error', () => {
    act(() => document.querySelector('button')!.click());
    expect((document.activeElement as HTMLInputElement).value).toBe('large');
    const group = document.querySelector('[role="radiogroup"]')!;
    expect(group.getAttribute('aria-invalid')).toBe('true');
    expect(document.getElementById(group.getAttribute('aria-describedby')!)?.textContent).toContain('smaller size');
});
