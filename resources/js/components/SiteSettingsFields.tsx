import { Tip } from '@/components/Tip';
import { useId, useState, type KeyboardEvent, type ReactNode } from 'react';

import { Minus, Plus, X } from '@/components/icons';

import { cn } from '@/lib/cn';
import { pluralWord } from '@/lib/format';
import { domainFrom } from '@/lib/validate';

import { Button } from './Button';
import { control, Field, TextInput, ValidationMessage } from './Field';

export function SiteNameField({
    value,
    hint,
    normalize,
    onChange,
    error,
}: {
    value: string;
    hint: ReactNode;
    normalize?: (value: string) => string;
    onChange: (value: string) => void;
    error?: string;
}) {
    return (
        <Field label="Name" hint={hint} error={error}>
            {({ id, describedBy, invalid }) => (
                <TextInput
                    id={id}
                    name="name"
                    aria-describedby={describedBy}
                    aria-invalid={invalid}
                    value={value}
                    onChange={(event) => onChange(event.target.value)}
                    onBlur={() => {
                        const next = normalize ? normalize(value) : value.trim();
                        if (value !== next) onChange(next);
                    }}
                    autoComplete="off"
                    autoCapitalize="none"
                    spellCheck={false}
                    required
                />
            )}
        </Field>
    );
}

/** What both site forms take. */
export interface WorkerSettingsValue {
    workers: number;
    queues: string[];
}

/** What the create form takes besides the basics. A site that exists has its own list of domains. */
export interface SiteSettingsValue extends WorkerSettingsValue {
    aliases: string[];
    www_redirect: boolean;
}

export const MAX_ALIASES = 20;
export const MAX_QUEUES = 10;
export const MIN_WORKERS = 1;
export const MAX_WORKERS = 8;

const DOMAIN = /^([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}$/;
const QUEUE = /^[A-Za-z0-9][A-Za-z0-9._-]*$/;

/** `www.shop.example.com` ↔ `shop.example.com`, as the backend computes it. */
export function wwwCounterpart(domain: string): string {
    return domain.startsWith('www.') ? domain.slice(4) : `www.${domain}`;
}

/** The errors of one list field: `aliases` itself and each `aliases.N`. */
function listErrors(errors: Record<string, string | undefined>, field: string, items: string[]) {
    // An index the list no longer has (the item was removed) still deserves to be seen.
    const orphans = Object.entries(errors)
        .filter(
            ([key, message]) =>
                message && key.startsWith(`${field}.`) && Number(key.slice(field.length + 1)) >= items.length,
        )
        .map(([, message]) => message);
    const general = [errors[field], ...orphans].filter(Boolean).join(' ') || undefined;
    const perItem = items
        .map((item, index) => ({ item, message: errors[`${field}.${index}`] }))
        .filter((entry): entry is { item: string; message: string } => Boolean(entry.message));
    return { general, perItem };
}

/** True when any error belongs to these fields (`aliases`, `aliases.3`, `workers`…). */
export function hasSettingsError(errors: Record<string, string | undefined>): boolean {
    return Object.keys(errors).some(
        (key) => /^(aliases|www_redirect|workers|queues)(\.\d+)?$/.test(key) && errors[key],
    );
}

interface SiteSettingsFieldsProps {
    /** The site's domain; empty on the create form until it is typed. */
    domain: string;
    value: SiteSettingsValue;
    onChange: (next: SiteSettingsValue) => void;
    errors: Record<string, string | undefined>;
    disabled?: boolean;
    /** The worker template unit, e.g. `shop-example-com-worker@.service`, to name the instances. */
    workerUnit?: string;
}

/** Aliases, the www redirect, workers and queues of a new site. */
export function SiteSettingsFields({ domain, value, onChange, errors, disabled, workerUnit }: SiteSettingsFieldsProps) {
    const set = <K extends keyof SiteSettingsValue>(key: K, next: SiteSettingsValue[K]) =>
        onChange({ ...value, [key]: next });
    const counterpart = domain ? wwwCounterpart(domain) : '';
    const toApex = domain.startsWith('www.');

    return (
        <div className="flex flex-col gap-5">
            <ChipsField
                label="Aliases"
                hint="Other domains that serve the same app, like shop.example.net. Point their DNS at the server too; each gets its own certificate."
                items={value.aliases}
                onChange={(next) => set('aliases', next)}
                max={MAX_ALIASES}
                placeholder="www.other-domain.com"
                addLabel="Add alias"
                normalise={(raw) => domainFrom(raw)}
                check={(item, items) =>
                    !DOMAIN.test(item)
                        ? 'Enter a domain without https:// or a path, like shop.example.net.'
                        : item === domain
                          ? 'This is the site’s own domain.'
                          : value.www_redirect && item === counterpart
                            ? `${item} already redirects to ${domain}. Turn the redirect off to make it an alias.`
                            : items.includes(item)
                              ? 'That alias is already on the list.'
                              : undefined
                }
                errors={listErrors(errors, 'aliases', value.aliases)}
                disabled={disabled}
            />

            <Switch
                label={
                    domain ? (
                        <>
                            Redirect{' '}
                            <code className="rounded-[4px] border border-line bg-subtle px-1 font-mono text-[11.5px] [overflow-wrap:anywhere]">
                                {counterpart}
                            </code>
                        </>
                    ) : (
                        'Redirect the www address'
                    )
                }
                description={
                    domain
                        ? toApex
                            ? `Visitors to ${counterpart} land on ${domain}, with the same path. Point both at the server.`
                            : `Visitors to ${counterpart} land on ${domain}, with the same path. Point both at the server; each gets its own certificate.`
                        : 'Type the domain first. Visitors to its www (or bare) twin then land on it.'
                }
                checked={value.www_redirect}
                onChange={(next) => set('www_redirect', next)}
                error={errors.www_redirect}
                disabled={disabled}
            />

            <WorkerFields
                value={value}
                onChange={(next) => onChange({ ...value, ...next })}
                errors={errors}
                disabled={disabled}
                workerUnit={workerUnit}
            />
        </div>
    );
}

/** Workers and queues: the controls both site forms share. */
export function WorkerFields({
    value,
    onChange,
    errors,
    disabled,
    workerUnit,
    only,
}: Omit<SiteSettingsFieldsProps, 'domain' | 'value' | 'onChange'> & {
    /** One of the two, where each has its own sheet. */
    only?: keyof WorkerSettingsValue;
    value: WorkerSettingsValue;
    onChange: (next: WorkerSettingsValue) => void;
}) {
    const set = <K extends keyof WorkerSettingsValue>(key: K, next: WorkerSettingsValue[K]) =>
        onChange({ workers: value.workers, queues: value.queues, [key]: next });
    const instances = workerUnit
        ? Array.from({ length: value.workers }, (_, i) => workerUnit.replace('@.', `@${i + 1}.`))
        : [];

    return (
        <div className="flex flex-col gap-5">
            {only !== 'queues' && (
                <Stepper
                    label="Queue workers"
                    value={value.workers}
                    min={MIN_WORKERS}
                    max={MAX_WORKERS}
                    onChange={(next) => set('workers', next)}
                    error={errors.workers}
                    disabled={disabled}
                    unit={['worker', 'workers']}
                    hint={
                        instances.length > 0 ? (
                            <>
                                One systemd instance each:{' '}
                                <code className="font-mono text-meta [overflow-wrap:anywhere]">
                                    {instances.length > 2
                                        ? `${instances[0]} … ${instances[instances.length - 1]}`
                                        : instances.join(', ')}
                                </code>
                            </>
                        ) : (
                            'Each worker is its own systemd instance, so jobs run side by side. 1 to 8.'
                        )
                    }
                />
            )}

            {only !== 'workers' && (
                <ChipsField
                    label="Queues"
                    hint="The queues the workers take jobs from, highest priority first. None: the default queue."
                    items={value.queues}
                    onChange={(next) => set('queues', next)}
                    max={MAX_QUEUES}
                    placeholder="reports"
                    addLabel="Add queue"
                    normalise={(raw) => raw.trim()}
                    check={(item, items) =>
                        item.length > 64
                            ? 'Keep a queue name to 64 characters.'
                            : !QUEUE.test(item)
                              ? 'Use letters, digits, dots, dashes and underscores, like high or emails.'
                              : items.includes(item)
                                ? 'That queue is already on the list.'
                                : undefined
                    }
                    errors={listErrors(errors, 'queues', value.queues)}
                    disabled={disabled}
                    ordered
                />
            )}
        </div>
    );
}

// --------------------------------------------------------------------- chips

interface ChipsFieldProps {
    label: string;
    hint: ReactNode;
    items: string[];
    onChange: (items: string[]) => void;
    max: number;
    placeholder: string;
    addLabel: string;
    normalise: (raw: string) => string;
    /** Why an item can't be added, or undefined when it can. */
    check: (item: string, items: string[]) => string | undefined;
    errors: { general?: string; perItem: Array<{ item: string; message: string }> };
    disabled?: boolean;
    /** Numbered chips, for a list whose order matters. */
    ordered?: boolean;
}

/** A list of short values as chips, with a text box to add one and × to remove one. */
export function ChipsField({
    label,
    hint,
    items,
    onChange,
    max,
    placeholder,
    addLabel,
    normalise,
    check,
    errors,
    disabled,
    ordered = false,
}: ChipsFieldProps) {
    const id = useId();
    const [draft, setDraft] = useState('');
    const [localError, setLocalError] = useState<string | null>(null);
    const full = items.length >= max;
    const badItems = new Set(errors.perItem.map((entry) => entry.item));
    const invalid = Boolean(localError || errors.general || errors.perItem.length > 0);

    function add() {
        const item = normalise(draft);
        if (!item) {
            setLocalError(null);
            return;
        }
        const problem = full ? `There is room for ${max}. Remove one first.` : check(item, items);
        if (problem) {
            setLocalError(problem);
            return;
        }
        onChange([...items, item]);
        setDraft('');
        setLocalError(null);
    }

    function onKeyDown(event: KeyboardEvent<HTMLInputElement>) {
        if (event.key === 'Enter' || event.key === ',') {
            event.preventDefault();
            add();
        } else if (event.key === 'Backspace' && draft === '' && items.length > 0) {
            onChange(items.slice(0, -1));
        }
    }

    const describedBy = [`${id}-hint`, invalid ? `${id}-error` : null].filter(Boolean).join(' ');

    return (
        <div className="flex flex-col gap-1.5">
            <label htmlFor={id} className="text-[12.5px] font-medium text-fg">
                {label}
                <span className="num ml-2 text-[11px] font-normal text-fg-muted">
                    {items.length}/{max}
                </span>
            </label>
            {items.length > 0 && (
                <ul aria-label={label} className="flex flex-wrap gap-1.5">
                    {items.map((item, index) => {
                        const bad = badItems.has(item);
                        return (
                            <li
                                key={item}
                                className={cn(
                                    'inline-flex min-h-7 max-w-full min-w-0 items-center gap-1 rounded-md border pr-0.5 pl-2.5 font-mono text-[11.5px]',
                                    bad
                                        ? 'border-danger-line bg-danger-muted text-danger-fg'
                                        : 'border-line bg-subtle text-fg',
                                )}
                            >
                                {ordered && (
                                    <span aria-hidden="true" className="text-fg-muted">
                                        {index + 1}.
                                    </span>
                                )}
                                <span className="min-w-0 [overflow-wrap:anywhere]">{item}</span>
                                <Tip text={`Remove ${item}`}>
                                    <button
                                        type="button"
                                        onClick={() => onChange(items.filter((_, i) => i !== index))}
                                        disabled={disabled}
                                        aria-label={`Remove ${item}`}
                                        className="touch-label grid size-6 shrink-0 place-items-center rounded-full text-fg-muted hover:bg-hover hover:text-fg disabled:opacity-50 pointer-coarse:size-8"
                                    >
                                        <X size={14} aria-hidden="true" />
                                        <span className="touch-only">Remove</span>
                                    </button>
                                </Tip>
                            </li>
                        );
                    })}
                </ul>
            )}
            <div className="flex flex-wrap gap-2">
                <input
                    id={id}
                    value={draft}
                    onChange={(event) => {
                        setDraft(event.target.value);
                        if (localError) {
                            setLocalError(null);
                        }
                    }}
                    onKeyDown={onKeyDown}
                    onBlur={() => draft.trim() && add()}
                    placeholder={full ? `${max} is the most` : placeholder}
                    disabled={disabled || full}
                    aria-describedby={describedBy}
                    aria-invalid={invalid}
                    autoComplete="off"
                    autoCapitalize="none"
                    spellCheck={false}
                    className={cn(control, 'w-auto min-w-0 flex-[1_1_200px] font-mono sm:text-ui')}
                />
                <Button
                    variant="default"
                    icon={Plus}
                    onClick={add}
                    disabled={disabled || full}
                    className="beside-field"
                >
                    {addLabel}
                </Button>
            </div>
            <p id={`${id}-hint`} className="prose-width text-[11.5px] leading-normal text-fg-muted">
                {hint}
            </p>
            {invalid && (
                <div id={`${id}-error`} className="flex flex-col gap-0.5">
                    {localError && <ValidationMessage>{localError}</ValidationMessage>}
                    {errors.general && <ValidationMessage>{errors.general}</ValidationMessage>}
                    {errors.perItem.map((entry) => (
                        <ValidationMessage key={entry.item}>
                            <span className="font-mono">{entry.item}</span>: {entry.message}
                        </ValidationMessage>
                    ))}
                </div>
            )}
        </div>
    );
}

// -------------------------------------------------------------------- switch

interface SwitchProps {
    label: ReactNode;
    description: ReactNode;
    checked: boolean;
    onChange: (checked: boolean) => void;
    error?: string;
    disabled?: boolean;
}

/** An on/off switch with its label and what it does. */
export function Switch({ label, description, checked, onChange, error, disabled }: SwitchProps) {
    const id = useId();
    return (
        <div className="flex flex-col gap-1.5">
            <div className="flex items-start gap-3">
                <button
                    id={id}
                    type="button"
                    role="switch"
                    aria-checked={checked}
                    aria-describedby={`${id}-desc${error ? ` ${id}-error` : ''}`}
                    aria-invalid={Boolean(error) || undefined}
                    aria-labelledby={`${id}-label`}
                    onClick={() => onChange(!checked)}
                    disabled={disabled}
                    className={cn(
                        'tap-compact relative mt-0.5 h-5 w-9 shrink-0 rounded-full border transition-colors duration-150 disabled:cursor-not-allowed disabled:opacity-50 pointer-coarse:mt-0 pointer-coarse:h-6 pointer-coarse:w-11',
                        checked ? 'border-transparent bg-mark' : 'border-line-strong bg-control',
                        error && 'border-danger-emphasis',
                    )}
                >
                    <span
                        aria-hidden="true"
                        className={cn(
                            'absolute top-1/2 left-0.5 size-3.5 -translate-y-1/2 rounded-full shadow-xs transition-transform duration-200 ease-in-out motion-reduce:transition-none pointer-coarse:size-[18px]',
                            checked ? 'translate-x-4 bg-fg-on-emphasis pointer-coarse:translate-x-5' : 'bg-fg-muted',
                        )}
                    />
                </button>
                <div className="flex min-w-0 flex-col gap-0.5">
                    <label id={`${id}-label`} htmlFor={id} className="text-[12.5px] font-medium text-fg">
                        {label}
                    </label>
                    <span id={`${id}-desc`} className="prose-width text-[11.5px] leading-normal text-fg-muted">
                        {description}
                    </span>
                </div>
            </div>
            {error && <ValidationMessage id={`${id}-error`}>{error}</ValidationMessage>}
        </div>
    );
}

// ------------------------------------------------------------------- stepper

interface StepperProps {
    label: string;
    value: number;
    min: number;
    max: number;
    onChange: (value: number) => void;
    hint?: ReactNode;
    error?: string;
    disabled?: boolean;
    /** Singular and plural, for the screen-reader value: "3 workers". */
    unit: [string, string];
}

/** − 3 + for a small whole number. A button at its limit keeps focus, so it is not `disabled`. */
export function Stepper({ label, value, min, max, onChange, hint, error, disabled, unit }: StepperProps) {
    const id = useId();
    const step = (by: number) => onChange(Math.min(max, Math.max(min, value + by)));
    const buttonClass =
        'grid h-full w-9 shrink-0 place-items-center bg-control text-fg-muted transition-colors duration-100 hover:bg-control-hover hover:text-fg disabled:cursor-not-allowed disabled:opacity-50 aria-disabled:cursor-not-allowed aria-disabled:opacity-50 pointer-coarse:w-11';
    return (
        <div className="flex flex-col gap-1.5">
            <span id={`${id}-label`} className="text-[12.5px] font-medium text-fg">
                {label}
            </span>
            <div
                role="group"
                aria-labelledby={`${id}-label`}
                aria-describedby={
                    [hint ? `${id}-hint` : null, error ? `${id}-error` : null].filter(Boolean).join(' ') || undefined
                }
                className="flex h-8 w-fit items-stretch divide-x divide-line-strong/80 overflow-hidden rounded-md border border-line-strong/80 max-lg:h-[46px] pointer-coarse:h-[46px]"
            >
                <Tip text={`Fewer ${unit[1]}`}>
                    <button
                        type="button"
                        onClick={() => step(-1)}
                        disabled={disabled}
                        aria-disabled={value <= min || undefined}
                        aria-label={`Fewer ${unit[1]}`}
                        aria-invalid={Boolean(error) || undefined}
                        className={buttonClass}
                    >
                        <Minus size={14} aria-hidden="true" />
                    </button>
                </Tip>
                <output
                    aria-live="polite"
                    className="num flex min-w-12 items-center justify-center gap-1 bg-sunken px-2 text-[12.5px] font-medium"
                >
                    {value}
                    <span className="sr-only pointer-coarse:not-sr-only"> {pluralWord(value, ...unit)}</span>
                </output>
                <Tip text={`More ${unit[1]}`}>
                    <button
                        type="button"
                        onClick={() => step(1)}
                        disabled={disabled}
                        aria-disabled={value >= max || undefined}
                        aria-label={`More ${unit[1]}`}
                        aria-invalid={Boolean(error) || undefined}
                        className={buttonClass}
                    >
                        <Plus size={14} aria-hidden="true" />
                    </button>
                </Tip>
            </div>
            {hint && (
                <p id={`${id}-hint`} className="prose-width text-[11.5px] leading-normal text-fg-muted">
                    {hint}
                </p>
            )}
            {error && <ValidationMessage id={`${id}-error`}>{error}</ValidationMessage>}
        </div>
    );
}
