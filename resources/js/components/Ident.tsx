import { Link } from '@inertiajs/react';
import { Check, Copy, ExternalLink, Terminal } from '@/components/icons';
import { useCallback, useEffect, useState, type MouseEvent } from 'react';

import { commitLink } from '@/lib/commit';
import { cn } from '@/lib/cn';
import { announce } from '@/lib/announce';
import { shortSha } from '@/lib/format';

import { notify } from './Toast';

export type IdentKind = 'sha' | 'ip' | 'unit' | 'domain' | 'text';

/** Copies text and reports `copied` for 1200 ms by default. */
export function useCopy(duration = 1200): [string | null, (value: string, key?: string) => void] {
    const [copied, setCopied] = useState<string | null>(null);

    useEffect(() => {
        if (copied === null) {
            return;
        }
        const timer = window.setTimeout(() => setCopied(null), duration);
        return () => window.clearTimeout(timer);
    }, [copied, duration]);

    const copy = useCallback((value: string, key = 'value') => {
        if (!navigator.clipboard) {
            notify('error', 'This browser blocked the clipboard. Select the text and copy it by hand.');
            return;
        }
        navigator.clipboard.writeText(value).then(
            () => setCopied(key),
            () => notify('error', 'Couldn’t reach the clipboard. Select the text and copy it by hand.'),
        );
    }, []);

    return [copied, copy];
}

/** Copies from anywhere (the palette, a shortcut) and says so with a toast. */
export function copyText(value: string, what: string): void {
    if (!navigator.clipboard) {
        notify('error', 'This browser blocked the clipboard.');
        return;
    }
    navigator.clipboard.writeText(value).then(
        () => notify('success', `Copied ${what}.`),
        () => notify('error', 'Couldn’t reach the clipboard.'),
    );
}

/** `ssh root@203.0.113.10`, with `-p` when the port isn't 22. IPv6 needs no brackets for ssh. */
export function sshCommand(ip: string, port?: number | null, user = 'root'): string {
    return `ssh ${user}@${ip}${port && port !== 22 ? ` -p ${port}` : ''}`;
}

interface IdentProps {
    value: string;
    kind?: IdentKind;
    /** What to show; defaults to the short SHA for `sha`, else the value. */
    display?: string;
    /** An in-panel link: a SHA's deployment, a server's page. */
    href?: string;
    /** `owner/name`: a SHA gets a ↗ to the commit on GitHub. */
    repo?: string | null;
    /** For `ip`: also offer "Copy SSH command". */
    ssh?: boolean;
    sshPort?: number | null;
    /** Spoken name of what it is, e.g. "commit", "IP address". */
    label?: string;
    /** Keep the copy icon visible, not only on hover and focus. */
    showCopy?: boolean;
    copyable?: boolean;
    className?: string;
}

const kindLabel: Record<IdentKind, string> = {
    sha: 'commit',
    ip: 'IP address',
    unit: 'unit name',
    domain: 'domain',
    text: 'value',
};

const iconButton =
    'tap-compact relative z-[1] inline-grid size-4 shrink-0 place-items-center rounded-sm text-fg-subtle transition-[opacity,color] duration-100 hover:bg-hover hover:text-fg pointer-coarse:h-7 pointer-coarse:w-11 pointer-coarse:last:-mr-3';

/**
 * A machine identifier (SHA, IP, unit, domain) in mono that does something:
 * click the copy icon to copy it (it turns into ✓ for a moment); a SHA links
 * to its deploy and to GitHub; an IP can copy the ssh command; a domain
 * opens the site. The icons appear on hover and focus, so rows stay quiet.
 * Safe inside a row whose link is a stretched overlay (they sit above it).
 */
export function Ident({
    value,
    kind = 'text',
    display,
    href,
    repo,
    ssh = false,
    sshPort,
    label,
    showCopy = false,
    copyable = true,
    className,
}: IdentProps) {
    const [copied, copy] = useCopy();
    const shown = display ?? (kind === 'sha' ? shortSha(value) : value);
    const what = label ?? kindLabel[kind];
    const reveal = showCopy
        ? ''
        : 'lg:opacity-0 group-hover/ident:opacity-100 group-focus-within/ident:opacity-100 focus-visible:opacity-100 pointer-coarse:opacity-100';

    const onCopy = (event: MouseEvent, text: string, key: string) => {
        event.preventDefault();
        event.stopPropagation();
        copy(text, key);
        announce(key === 'ssh' ? 'Copied the SSH command' : `Copied ${shown}`);
    };

    const text = href ? (
        <Link
            href={href}
            className="tap-compact relative z-[1] inline-flex items-center rounded-sm underline-offset-4 pointer-coarse:-my-1.5 pointer-coarse:py-1.5 hover:text-accent-fg hover:underline"
            title={kind === 'sha' ? value : undefined}
        >
            {shown}
        </Link>
    ) : (
        <span title={value} className="min-w-0 sm:truncate">
            {shown}
        </span>
    );

    const external =
        kind === 'sha'
            ? commitLink(repo, value)
            : kind === 'domain'
              ? { href: `https://${value}`, name: `Open ${value} in a new tab` }
              : null;

    return (
        <span className={cn('group/ident inline-flex max-w-full min-w-0 items-center gap-0.5 font-mono', className)}>
            {text}
            {copyable && (
                <button
                    type="button"
                    onClick={(event) => onCopy(event, value, 'value')}
                    aria-label={copied === 'value' ? 'Copied' : `Copy ${what} ${shown}`}
                    title={`Copy ${what}`}
                    className={cn(
                        iconButton,
                        'ml-0.5',
                        !href && 'pointer-coarse:-ml-2.5',
                        copied !== 'value' && reveal,
                    )}
                >
                    {copied === 'value' ? (
                        <Check size={12} aria-hidden="true" className="text-success-fg" />
                    ) : (
                        <Copy size={12} aria-hidden="true" />
                    )}
                </button>
            )}
            {kind === 'ip' && ssh && (
                <button
                    type="button"
                    onClick={(event) => onCopy(event, sshCommand(value, sshPort), 'ssh')}
                    aria-label={copied === 'ssh' ? 'Copied' : `Copy SSH command for ${value}`}
                    title={`Copy SSH command: ${sshCommand(value, sshPort)}`}
                    className={cn(iconButton, copied !== 'ssh' && reveal)}
                >
                    {copied === 'ssh' ? (
                        <Check size={12} aria-hidden="true" className="text-success-fg" />
                    ) : (
                        <Terminal size={12} aria-hidden="true" />
                    )}
                </button>
            )}
            {external && (
                <a
                    href={external.href}
                    target="_blank"
                    rel="noopener noreferrer"
                    aria-label={external.name}
                    title={external.name}
                    className={cn(iconButton, reveal)}
                    onClick={(event) => event.stopPropagation()}
                >
                    <ExternalLink size={12} aria-hidden="true" />
                </a>
            )}
        </span>
    );
}
