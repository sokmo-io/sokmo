// @vitest-environment happy-dom
import { act, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it } from 'vite-plus/test';
import { CheckboxCard } from './Checkbox';

function Harness({ disabled = false }: { disabled?: boolean }) {
    const [checked, setChecked] = useState(false);
    return (
        <CheckboxCard
            tone="danger"
            checked={checked}
            disabled={disabled}
            onCheckedChange={setChecked}
            label="Also delete the database"
            description="Permanently delete the remote PostgreSQL database and role."
        />
    );
}

function mount(disabled = false) {
    const host = document.createElement('div');
    document.body.append(host);
    act(() => createRoot(host).render(<Harness disabled={disabled} />));
    return host;
}

it('toggles from a click anywhere on the row and stays a labelled native checkbox', () => {
    const host = mount();
    const input = host.querySelector<HTMLInputElement>('input[type="checkbox"]')!;
    expect(input.checked).toBe(false);
    act(() => host.querySelector<HTMLElement>('label span span')!.click());
    expect(input.checked).toBe(true);
    expect(input.labels?.[0]?.textContent).toContain('Also delete the database');
    const describedBy = input.getAttribute('aria-describedby')!;
    expect(document.getElementById(describedBy)?.textContent).toContain('Permanently delete');
    act(() => input.click());
    expect(input.checked).toBe(false);
});

it('does not change while disabled', () => {
    const host = mount(true);
    const input = host.querySelector<HTMLInputElement>('input[type="checkbox"]')!;
    act(() => host.querySelector<HTMLElement>('label')!.click());
    expect(input.checked).toBe(false);
});
