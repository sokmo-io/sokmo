import { Link, usePage } from '@inertiajs/react';
import { useId, useRef, useState, type ComponentType } from 'react';

import { darkTones, useDarkTone, useIsDark, useTheme, type DarkTone, type ThemeChoice } from '@/hooks/useTheme';
import { cn } from '@/lib/cn';
import { initials } from '@/lib/format';
import type { AuthUser } from '@/types/shared';

import { ChevronUp, LogOut, Monitor, Moon, Settings, Shield, Sun, User } from './icons';

type IconComponent = ComponentType<{ size?: number; className?: string }>;

const themes: { value: ThemeChoice; label: string; Icon: IconComponent }[] = [
    { value: 'light', label: 'Light', Icon: Sun },
    { value: 'dark', label: 'Dark', Icon: Moon },
    { value: 'system', label: 'System', Icon: Monitor },
];

/** Swatch colours: each tone's canvas, as in app.css. */
const toneSwatch: Record<DarkTone, string> = { dimmed: '#1c2128', dark: '#07080a', black: '#000000' };
const toneLabel: Record<DarkTone, string> = { dimmed: 'Dimmed', dark: 'Dark', black: 'Black' };

const row = 'flex h-8 w-full items-center gap-2.5 rounded-md px-2 text-fg-2 hover:bg-hover hover:text-fg';

export function AccountMenu({ user, rail, tip }: { user: AuthUser; rail: boolean; tip: object }) {
    const id = useId();
    const { panel_version, panel_release } = usePage().props;
    const menu = useRef<HTMLDivElement>(null);
    const close = () => menu.current?.hidePopover();
    return (
        <div className="shrink-0 border-t border-line p-2">
            <button
                type="button"
                popoverTarget={id}
                aria-label={`Account, ${user.name}`}
                aria-controls={id}
                className={cn(
                    'flex min-h-10 w-full items-center gap-2 rounded-md px-2 text-ui hover:bg-hover',
                    rail && 'justify-center px-0',
                )}
                {...tip}
            >
                <Avatar name={user.name} />
                {!rail && (
                    <>
                        <span className="truncate">{user.name}</span>
                        <ChevronUp size={15} className="ml-auto text-fg-muted" />
                    </>
                )}
            </button>
            <div
                popover="auto"
                ref={menu}
                id={id}
                role="group"
                aria-label="Account"
                className="ui-popover origin-bottom-left fixed inset-auto bottom-14 left-2 m-0 max-h-[calc(100dvh-4rem)] w-[min(16rem,calc(100vw-1rem))] overflow-y-auto rounded-lg border border-line-strong bg-overlay p-1 text-ui text-fg shadow-popover"
            >
                <div className="flex items-center gap-2.5 px-2 pt-2 pb-2.5">
                    <Avatar name={user.name} large />
                    <div className="min-w-0">
                        <p className="truncate font-medium">{user.name}</p>
                        <p className="truncate text-xs text-fg-muted">{user.email}</p>
                    </div>
                </div>
                <Divider />
                <nav aria-label="Account" className="py-1">
                    <MenuLink href="/settings/profile" Icon={User} onClick={close}>
                        Profile
                    </MenuLink>
                    <MenuLink href="/settings/security" Icon={Shield} onClick={close}>
                        Security
                    </MenuLink>
                    <MenuLink href="/settings" Icon={Settings} onClick={close}>
                        Settings
                    </MenuLink>
                </nav>
                <Divider />
                <div className="px-2 py-2">
                    <ThemePicker />
                </div>
                <Divider />
                <div className="flex items-center gap-1 py-1">
                    <SignOut />
                    <Link
                        href="/settings/about"
                        onClick={close}
                        className="tap-compact inline-flex shrink-0 items-center gap-1.5 rounded-md px-2 py-1 font-mono text-[11px] text-fg-muted hover:text-fg"
                        aria-label={`About Sokmo v${panel_version}${panel_release ? (panel_release.security ? ', it has a security problem' : `, ${panel_release.version} is ready`) : ''}`}
                    >
                        {panel_release && (
                            <i
                                aria-hidden="true"
                                className={cn(
                                    'size-1.5 rounded-full',
                                    panel_release.security ? 'bg-danger-fg' : 'bg-accent-fg',
                                )}
                            />
                        )}
                        v{panel_version}
                    </Link>
                </div>
            </div>
        </div>
    );
}

function Avatar({ name, large = false }: { name: string; large?: boolean }) {
    return (
        <span
            aria-hidden="true"
            className={cn(
                'grid shrink-0 place-items-center rounded-full bg-raised font-mono text-fg-2',
                large ? 'size-8 text-xs' : 'size-6 text-[11px]',
            )}
        >
            {initials(name)}
        </span>
    );
}

function Divider() {
    return <div role="separator" className="mx-1 h-px bg-line" />;
}

function MenuLink({
    href,
    Icon,
    onClick,
    children,
}: {
    href: string;
    Icon: IconComponent;
    onClick: () => void;
    children: string;
}) {
    return (
        <Link href={href} onClick={onClick} className={row}>
            <Icon size={15} className="shrink-0 text-fg-muted" />
            {children}
        </Link>
    );
}

/** Theme as three icon buttons, and the dark tone as swatches while dark is showing. */
export function ThemePicker() {
    const [theme, setTheme] = useTheme();
    const [tone, setTone] = useDarkTone();
    const dark = useIsDark();
    const id = useId();
    return (
        <div className="grid gap-2.5">
            <div className="flex items-center justify-between gap-3">
                <span id={`${id}-theme`} className="text-fg-2">
                    Theme
                </span>
                <div role="radiogroup" aria-labelledby={`${id}-theme`} className="flex rounded-md bg-sunken p-0.5">
                    {themes.map(({ value, label, Icon }) => (
                        <label key={value} className="tap-compact cursor-pointer" title={label}>
                            <input
                                className="peer sr-only"
                                type="radio"
                                name={`${id}-theme`}
                                value={value}
                                aria-label={label}
                                checked={theme === value}
                                onChange={() => setTheme(value)}
                            />
                            <span className="grid h-6 w-7 place-items-center rounded-sm text-fg-muted transition-colors duration-150 peer-checked:bg-raised peer-checked:text-fg peer-checked:shadow-xs peer-focus-visible:outline-2 peer-focus-visible:outline-accent-fg hover:text-fg">
                                <Icon size={14} />
                            </span>
                        </label>
                    ))}
                </div>
            </div>
            {dark && (
                <div className="flex items-center justify-between gap-3">
                    <span id={`${id}-tone`} className="text-fg-2">
                        Dark tone
                    </span>
                    <div role="radiogroup" aria-labelledby={`${id}-tone`} className="flex items-center gap-2.5 pr-1">
                        {darkTones.map((choice) => (
                            <label key={choice} className="tap-compact cursor-pointer" title={toneLabel[choice]}>
                                <input
                                    className="peer sr-only"
                                    type="radio"
                                    name={`${id}-tone`}
                                    value={choice}
                                    aria-label={toneLabel[choice]}
                                    checked={tone === choice}
                                    onChange={() => setTone(choice)}
                                />
                                <span
                                    className="block size-[18px] rounded-full border border-line-strong ring-offset-2 ring-offset-overlay transition-shadow duration-150 peer-checked:ring-2 peer-checked:ring-accent-fg peer-focus-visible:outline-2 peer-focus-visible:outline-offset-4 peer-focus-visible:outline-accent-fg"
                                    style={{ background: toneSwatch[choice] }}
                                />
                            </label>
                        ))}
                    </div>
                </div>
            )}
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
            className={cn(row, 'flex-1')}
        >
            <LogOut size={15} className="shrink-0 text-fg-muted" />
            Sign out
        </Link>
    );
}
