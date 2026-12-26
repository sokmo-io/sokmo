import { useForm } from '@inertiajs/react';
import { useId, useState, type ReactNode } from 'react';

import { FileButton, KeyButton } from '@/components/Backups';
import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { FormAlert } from '@/components/FormAlert';
import { ChevronRight, Warning } from '@/components/icons';
import { Time } from '@/components/Time';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import type { SiteBackups } from '@/types/pages';

import { IconTile } from './Tile';

type AppKey = NonNullable<SiteBackups['app_key']>;

/** `asks` is what the closed row says when the key needs somebody. */
const appKeys: Record<AppKey, { asks?: string; words: (holds: string) => ReactNode }> = {
    saved: { words: () => 'Sokmo has a copy, encrypted.' },
    kept: {
        words: (holds) => `${holds} the key that was on the server, not the other one that was saved here.`,
    },
    changing: {
        asks: 'The server may not have the newest app keys yet.',
        words: (holds) =>
            `${holds} the newest keys. The server may still have the old ones, and the app may still use them. Keep the old ones too: what they encrypted can only be read with them.`,
    },
    waiting: {
        asks: 'The app may still use the old app keys, until it restarts.',
        words: (holds) => `${holds} the newest keys. Until the app restarts, it may still use the old ones.`,
    },
    unclear: {
        asks: 'Sokmo cannot tell which app key counts.',
        words: () =>
            'APP_KEY points to another value in .env, or is there twice with different values. Write the key itself under Environment.',
    },
    server: {
        asks: 'The app key is only on the server.',
        words: () =>
            'If the server is lost, nobody can read the encrypted data in a backup, such as two-factor secrets. Sokmo also saves the key by itself after the next deploy.',
    },
};

function KeyPart({
    title,
    asks,
    children,
    action,
}: {
    title: string;
    asks?: string;
    children: ReactNode;
    action: ReactNode;
}) {
    return (
        <li className="flex flex-wrap items-start justify-between gap-x-6 gap-y-3 py-4 first:pt-0 last:pb-0 sm:py-3.5 sm:first:pt-3.5 sm:last:pb-3.5">
            <div className="flex min-w-0 flex-[1_1_20rem] flex-col gap-1 text-[12.5px] leading-relaxed text-pretty [overflow-wrap:anywhere] text-fg-muted">
                <h3 className="text-[13px] leading-5 font-medium text-fg">{title}</h3>
                {asks && <p className="text-attention-fg">{asks}</p>}
                {children}
            </div>
            {action && <div className="ml-auto max-w-full">{action}</div>}
        </li>
    );
}

/** The app encrypts with a key that its first deploy made on the server. */
function SaveAppKey({ siteId }: { siteId: string }) {
    const form = useForm({});
    const errors = form.errors as Record<string, string | undefined>;
    return (
        <div className="flex flex-col items-end gap-2">
            <Button
                size="sm"
                variant="default"
                loading={form.processing}
                loadingText="Saving"
                onClick={() => form.post(`/sites/${siteId}/app-key`, { preserveScroll: true })}
            >
                Save it in Sokmo
            </Button>
            <FormAlert messages={[errors.app_key]} />
        </div>
    );
}

function Keys({ siteId, backups, reload }: { siteId: string; backups: SiteBackups; reload: string[] }) {
    const { backup_key, app_key, can_download_key, can_start } = backups;
    const downloaded = backup_key?.downloaded_at;
    const environment = (
        <Button size="sm" variant="default" href={`/sites/${siteId}/environment`}>
            Open the environment
        </Button>
    );
    const appKey = app_key && appKeys[app_key];
    return (
        <ul className="flex flex-col divide-y divide-line">
            <KeyPart
                title="Backup key"
                action={can_download_key && <KeyButton first={!downloaded} primary={false} reload={reload} />}
            >
                <p>
                    Opens the copies of every site in this team.{' '}
                    {backup_key
                        ? 'Sokmo keeps it too, encrypted. If you lose this panel and your own file, nobody can open them.'
                        : can_download_key
                          ? 'It is made when you download it.'
                          : 'It is made when the owner of this team downloads it.'}
                </p>
                {!backup_key ? null : downloaded ? (
                    <p>
                        <Time at={downloaded} prefix="Last downloaded " />.
                    </p>
                ) : (
                    <p className="text-attention-fg">Nobody downloaded it yet.</p>
                )}
            </KeyPart>
            {appKey && (
                <KeyPart
                    title="App key"
                    asks={appKey.asks}
                    action={
                        app_key === 'server' ? (
                            can_start && <SaveAppKey siteId={siteId} />
                        ) : app_key === 'unclear' ? (
                            can_download_key && environment
                        ) : (
                            <div className="flex flex-wrap items-start justify-end gap-2">
                                {app_key === 'changing' && environment}
                                {can_download_key && (
                                    <FileButton
                                        url={`/sites/${siteId}/app-key/file`}
                                        words="Download app key"
                                        missing="Couldn’t get the app key. Try again."
                                        primary={false}
                                    />
                                )}
                            </div>
                        )
                    }
                >
                    <p>Reads what the app encrypted itself. A restored database needs it.</p>
                    <p>
                        {appKey.words(
                            can_download_key && app_key !== 'saved' ? 'Sokmo and the file have' : 'Sokmo has',
                        )}
                    </p>
                </KeyPart>
            )}
            {!can_download_key && (
                <li className="py-3.5 text-[12.5px] leading-relaxed text-fg-muted max-sm:pb-0">
                    Only the owner of this team can download keys, because they open all of its data.
                </li>
            )}
        </ul>
    );
}

/** Both keys in one row: people need them once, and then only when Sokmo itself is gone. */
export function RecoveryKeys(props: { siteId: string; backups: SiteBackups; reload: string[] }) {
    const { backup_key, app_key } = props.backups;
    const [open, setOpen] = useState(false);
    const roomy = useRoomy();
    const list = useId();
    if (!backup_key && !app_key) return null;
    const asks = [
        backup_key && !backup_key.downloaded_at && 'Nobody downloaded the backup key yet.',
        app_key && appKeys[app_key].asks,
    ]
        .filter(Boolean)
        .join(' ');
    return (
        <Card as="section" aria-labelledby="keys-title" className={cn(asks && 'border-attention-line')}>
            <h2>
                <button
                    type="button"
                    aria-expanded={roomy ? open : undefined}
                    aria-controls={roomy ? list : undefined}
                    aria-haspopup={roomy ? undefined : 'dialog'}
                    onClick={() => setOpen(!open)}
                    className="focus-inset flex w-full items-center gap-3 rounded-lg px-4 py-3.5 text-left transition-colors duration-[120ms] hover:bg-hover"
                >
                    <IconTile icon={asks ? Warning : 'ssh-key'} tone={asks ? 'warn' : 'plain'} />
                    <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                        <span id="keys-title" className="text-title text-fg">
                            Recovery keys
                        </span>
                        <span
                            className={cn('text-[12.5px] leading-[18px]', asks ? 'text-attention-fg' : 'text-fg-muted')}
                        >
                            {asks ||
                                (!backup_key
                                    ? 'There is no backup key yet. Without one, Sokmo makes no copies.'
                                    : app_key
                                      ? 'Keep both keys somewhere safe, in case you lose access to Sokmo.'
                                      : 'Keep the backup key somewhere safe, in case you lose access to Sokmo.')}
                        </span>
                    </span>
                    <ChevronRight
                        size={16}
                        aria-hidden="true"
                        className={cn('ui-chevron shrink-0 text-fg-subtle', roomy && open && 'rotate-90')}
                    />
                </button>
            </h2>
            {roomy ? (
                <div id={list} hidden={!open}>
                    {open && (
                        <div className="border-t border-line px-4 motion-safe:animate-fade-in">
                            <Keys {...props} />
                        </div>
                    )}
                </div>
            ) : (
                <Dialog open={open} onClose={() => setOpen(false)} title="Recovery keys" closeButton>
                    <Keys {...props} />
                </Dialog>
            )}
        </Card>
    );
}
