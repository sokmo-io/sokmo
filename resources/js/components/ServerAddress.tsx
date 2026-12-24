import { Check, Copy, Terminal } from '@/components/icons';
import { announce } from '@/lib/announce';
import { cn } from '@/lib/cn';

import { sshCommand, useCopy } from './Ident';

/** A server that nobody has connected yet has none: its own page gets 0.0.0.0, and a list gets nothing. */
export const knownAddress = (ip: string) => ip !== '' && ip !== '0.0.0.0';

/** The address of a server. A click anywhere on it copies it, also inside a row or card that opens the server. */
export function ServerAddress({ ip, className }: { ip: string; className?: string }) {
    const [copied, copy] = useCopy();
    if (!knownAddress(ip)) return null;
    const done = copied !== null;
    const Mark = done ? Check : Copy;
    return (
        <button
            type="button"
            onClick={(event) => {
                event.preventDefault();
                event.stopPropagation();
                copy(ip);
                announce(`Copied ${ip}`);
            }}
            aria-label={`Copy the IP address ${ip}`}
            title={done ? 'Copied' : `Copy ${ip}`}
            className={cn(
                'tap-compact group/ip relative z-10 inline-flex max-w-full min-w-0 items-center gap-1.5 rounded-sm text-left font-mono transition-colors duration-100 hover:text-fg',
                className,
            )}
        >
            <span className="min-w-0 [overflow-wrap:anywhere] lg:truncate">{ip}</span>
            <Mark
                size={13}
                strokeWidth={done ? 2.25 : 1.75}
                aria-hidden="true"
                className={cn(
                    'shrink-0 transition-colors duration-100',
                    done ? 'text-success-fg' : 'text-fg-subtle group-hover/ip:text-accent-fg',
                )}
            />
        </button>
    );
}

const half =
    'focus-inset tap-compact flex h-full items-center transition-colors duration-[120ms] hover:bg-hover hover:text-fg';

/** In the menu of a server, so it is there on each of its pages: the address, and the command to sign in. */
export function AddressRow({ ip, sshPort }: { ip: string; sshPort?: number | null }) {
    const [copied, copy] = useCopy();
    const command = sshCommand(ip, sshPort);
    const mark = (key: string, Glyph: typeof Copy) =>
        copied === key ? (
            <Check size={13} strokeWidth={2.25} aria-hidden="true" className="shrink-0 text-success-fg" />
        ) : (
            <Glyph size={13} strokeWidth={1.75} aria-hidden="true" className="shrink-0 text-fg-subtle" />
        );
    return (
        <div className="flex h-9 border-t border-line-muted text-[12px] text-fg-2">
            <button
                type="button"
                onClick={() => {
                    copy(ip, 'ip');
                    announce(`Copied ${ip}`);
                }}
                aria-label={`Copy the IP address ${ip}`}
                title={copied === 'ip' ? 'Copied' : `Copy ${ip}`}
                className={cn(half, 'min-w-0 flex-1 justify-between gap-2 px-2.5 font-mono')}
            >
                <span className="trim-text truncate py-1">{ip}</span>
                {mark('ip', Copy)}
            </button>
            <button
                type="button"
                onClick={() => {
                    copy(command, 'ssh');
                    announce('Copied the SSH command');
                }}
                aria-label="Copy the SSH command"
                title={copied === 'ssh' ? 'Copied' : `Copy ${command}`}
                className={cn(half, 'w-9 shrink-0 justify-center border-l border-line-muted')}
            >
                {mark('ssh', Terminal)}
            </button>
        </div>
    );
}
