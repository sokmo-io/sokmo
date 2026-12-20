import { Link, usePage } from '@inertiajs/react';
import { useId, useRef, useState } from 'react';

import { darkTones, useDarkTone, useIsDark, useTheme, type DarkTone, type ThemeChoice } from '@/hooks/useTheme';
import { cn } from '@/lib/cn';
import { initials } from '@/lib/format';
import type { AuthUser } from '@/types/shared';

import { ChevronUp, LogOut } from './icons';

const themes: ThemeChoice[] = ['light', 'dark', 'system'];

/** Swatch colours: each tone's canvas, as in app.css. */
const toneSwatch: Record<DarkTone, string> = { dimmed: '#1c2128', dark: '#07080a', black: '#000000' };
const item = 'flex min-h-10 w-full items-center gap-2 rounded-md px-2 hover:bg-hover';

export function AccountMenu({ user, rail, tip }: { user: AuthUser; rail: boolean; tip: object }) {
    const id = useId();
    const { panel_version } = usePage().props;
    const menu = useRef<HTMLDivElement>(null);
    const close = () => menu.current?.hidePopover();
    return (
        <div className="shrink-0 border-t border-line p-2">
            <button
                type="button"
                popoverTarget={id}
                aria-label={`Account, ${user.name}`}
                aria-controls={id}
                className={cn(item, 'text-ui', rail && 'justify-center px-0')}
                {...tip}
            >
                <span
                    aria-hidden="true"
                    className="grid size-6 shrink-0 place-items-center rounded-full bg-raised font-mono text-[11px]"
                >
                    {initials(user.name)}
                </span>
                {!rail && (
                    <>
                        <span className="truncate">{user.name}</span>
                        <ChevronUp size={15} className="ml-auto" />
                    </>
                )}
            </button>
            <div
                popover="auto"
                ref={menu}
                id={id}
                role="group"
                aria-label="Account"
                className="fixed inset-auto bottom-14 left-2 m-0 max-h-[calc(100dvh-4rem)] w-[min(17rem,calc(100vw-1rem))] overflow-y-auto rounded-lg border border-line-strong bg-overlay p-1.5 text-ui text-fg shadow-popover"
            >
                <p className="px-2 py-2 text-fg-muted [overflow-wrap:anywhere]">{user.email}</p>
                <Link className={item} href="/settings/profile" onClick={close}>
                    Profile
                </Link>
                <Link className={item} href="/settings/security" onClick={close}>
                    Security
                </Link>
                <ThemePicker />
                <Link href="/settings/about" onClick={close} className={cn(item, 'font-mono text-xs text-fg-muted')}>
                    Sokmo v{panel_version}
                </Link>
                <div className="mt-1 border-t border-line pt-1">
                    <SignOut />
                </div>
            </div>
        </div>
    );
}

export function ThemePicker() {
    const [theme, setTheme] = useTheme();
    const [tone, setTone] = useDarkTone();
    const dark = useIsDark();
    const id = useId();
    return (
        <div className="mx-2 my-2 grid gap-2">
            <Choice id={`${id}-theme`} label="Theme" options={themes} value={theme} onChange={setTheme} />
            {dark && (
                <Choice
                    id={`${id}-tone`}
                    label="Dark tone"
                    options={darkTones}
                    value={tone}
                    onChange={setTone}
                    swatch={(choice) => toneSwatch[choice]}
                />
            )}
        </div>
    );
}

function Choice<T extends string>({
    id,
    label,
    options,
    value,
    onChange,
    swatch,
}: {
    id: string;
    label: string;
    options: T[];
    value: T;
    onChange: (next: T) => void;
    swatch?: (choice: T) => string;
}) {
    return (
        <div className="flex items-center justify-between gap-3">
            <span id={`${id}-label`} className="text-xs text-fg-muted">
                {label}
            </span>
            <div
                role="radiogroup"
                aria-labelledby={`${id}-label`}
                className="grid w-52 grid-cols-3 rounded-md bg-sunken p-0.5"
            >
                {options.map((choice) => (
                    <label key={choice} className="tap-compact cursor-pointer">
                        <input
                            className="peer sr-only"
                            type="radio"
                            name={id}
                            value={choice}
                            checked={value === choice}
                            onChange={() => onChange(choice)}
                        />
                        <span className="flex h-7 items-center justify-center gap-1.5 rounded-sm text-xs text-fg-muted peer-checked:bg-raised peer-checked:text-fg peer-checked:shadow-xs peer-focus-visible:outline-2 peer-focus-visible:outline-accent-fg">
                            {swatch && (
                                <i
                                    aria-hidden="true"
                                    className="size-2.5 shrink-0 rounded-full border border-line-strong"
                                    style={{ background: swatch(choice) }}
                                />
                            )}
                            {choice[0].toUpperCase() + choice.slice(1)}
                        </span>
                    </label>
                ))}
            </div>
        </div>
    );
}

export function SignOut() {
    const [pending, setPending] = useState(false);
    return (
        <Link
            href="/logout"
            method="post"
            as="button"
            disabled={pending}
            aria-busy={pending}
            onStart={() => setPending(true)}
            onFinish={() => setPending(false)}
            className={item}
        >
            <LogOut size={16} />
            Sign out
        </Link>
    );
}
