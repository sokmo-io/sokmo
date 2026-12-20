import { useId } from 'react';
import { ValidationMessage } from '@/components/Field';
import type { TokenScope } from '@/types/models';

export const SCOPES: Array<{ value: TokenScope; label: string; description: string }> = [
    { value: 'read', label: 'Read', description: 'List, status and logs' },
    {
        value: 'deploy',
        label: 'Deploy',
        description: 'Also deploy, roll back and restart processes',
    },
    {
        value: 'admin',
        label: 'Admin',
        description: 'Also create sites and install commands, set environment keys and read Config values',
    },
];

export const rank: Record<TokenScope, number> = { read: 0, deploy: 1, admin: 2 };

/** Three radio rows. The selected row's fill stays inside the column: no bleed past the page's edge. */
export function ScopePicker({
    value,
    onChange,
    error,
    label = 'Scope',
    max = 'admin',
}: {
    value: TokenScope;
    onChange: (value: TokenScope) => void;
    error?: string;
    max?: TokenScope;
    label?: string;
}) {
    const id = useId();
    return (
        <fieldset className="flex flex-col gap-1.5" aria-describedby={error ? `${id}-error` : undefined}>
            <legend className="mb-1.5 text-[12.5px] font-medium text-fg">{label}</legend>
            <div className="flex flex-col gap-1">
                {SCOPES.map((option) => (
                    <label
                        key={option.value}
                        className="flex min-h-10 cursor-pointer items-start gap-2.5 rounded-md border border-line px-2.5 py-2 transition-colors duration-[120ms] hover:border-line-strong has-disabled:cursor-not-allowed has-disabled:opacity-50 has-checked:border-accent-line has-checked:bg-accent-muted has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-(--color-ring)"
                    >
                        <input
                            type="radio"
                            name="scope"
                            value={option.value}
                            disabled={rank[option.value] > rank[max]}
                            checked={value === option.value}
                            onChange={() => onChange(option.value)}
                            className="mt-0.5 size-4 shrink-0 accent-accent focus-visible:outline-none"
                        />
                        <span className="flex min-w-0 flex-col gap-0.5">
                            <span className="text-[12.5px] font-medium text-fg">{option.label}</span>
                            <span className="text-[12px] leading-snug text-fg-muted">{option.description}</span>
                        </span>
                    </label>
                ))}
            </div>
            {error && <ValidationMessage id={`${id}-error`}>{error}</ValidationMessage>}
        </fieldset>
    );
}
