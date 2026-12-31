import { router, useForm } from '@inertiajs/react';
import { useState, type FormEvent, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { FileButton } from '@/components/Backups';
import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { Field } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
import { Icon, type IconSource } from '@/components/Icon';
import { ArrowRight, Plus, Shield } from '@/components/icons';
import { Logo } from '@/components/Logo';
import { FoldedCard } from '@/components/Phone';
import { StorageMark } from '@/components/StorageMark';
import { named, Picker } from '@/components/Picker';
import { Time } from '@/components/Time';
import { useLivePoll } from '@/hooks/useLivePoll';
import { useNow } from '@/hooks/useNow';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { formatBytes, plural } from '@/lib/format';
import type { PanelCopyState, StorageOption } from '@/types/models';

import { NightLegend, NightRow } from './NightMark';
import { StateTile, type TileState } from '@/components/Tile';

const reload = ['panel_copy', 'backup_key'];
const DAY = 86_400_000;

interface Half {
    icon: IconSource | 'logo' | 'storage';
    state: TileState;
    title: ReactNode;
    note: ReactNode;
}

interface Words {
    title: string;
    text: string;
    halves: [Half, Half, Half];
}

/** Both halves are there, fit each other, and nothing failed: the card is quiet and stands under the backups. */
export const panelIsSafe = (copy: PanelCopyState) =>
    copy.storage !== null &&
    copy.last_good !== null &&
    copy.downloaded_at !== null &&
    copy.file_outdated === null &&
    !copy.settings_unreadable &&
    copy.problem === null &&
    !copy.unknown;

const tooOld = {
    keys: 'The keys of Sokmo changed after your download. Only a new file opens everything in the copies.',
    place: 'The copies now go to another place. Only a new file leads there.',
    settings: 'Your file does not list your own settings as they are now. Only a new file has the right list.',
};

/** The recovery file has the key of the team too, so it takes the place of the backup key. */
export const fileInstead = (copy: PanelCopyState | null) => Boolean(copy?.storage);

/** Its state is one that only a newer version of Sokmo knows. */
const NEWEST_UNKNOWN = 'Newest copy: Unknown';

/** The first night says nothing yet. */
const nightsShown = (copy: PanelCopyState) =>
    copy.last_good && (panelIsSafe(copy) || copy.unknown || copy.problem !== null) ? copy.nights : [];

/** The half of the copy while nothing is wrong. */
function copyHalf({ last_good: good, active, unknown }: PanelCopyState, bucket: string | undefined): Half {
    if (!good) {
        return {
            icon: 'storage',
            state: unknown ? 'wait' : 'running',
            title: unknown ? 'Unknown' : 'Making the first copy',
            note: `Goes to ${bucket}`,
        };
    }
    return {
        icon: 'storage',
        state: unknown ? 'wait' : active ? 'running' : 'ok',
        title: <Time at={good.at} mode="near" prefix="Copied " />,
        note: unknown ? NEWEST_UNKNOWN : `${bucket}${good.bytes ? `, ${formatBytes(good.bytes)}` : ''}`,
    };
}

/** The half of the copy after a failure. */
function failedHalf({ last_good: good, active, unknown }: PanelCopyState, bucket: string | undefined): Half {
    const kept = good ? `It is kept${good.bytes ? `, ${formatBytes(good.bytes)}` : ''}` : `Goes to ${bucket}`;
    return {
        icon: 'storage',
        state: unknown ? 'wait' : active ? 'running' : 'failed',
        title: good ? <Time at={good.at} mode="day" prefix="Last copy: " /> : 'No copy yet',
        note: unknown ? NEWEST_UNKNOWN : active ? 'Sokmo tries again' : kept,
    };
}

function fileHalf(copy: PanelCopyState): Half {
    const { downloaded_at: stored, file_outdated: outdated } = copy;
    return {
        icon: 'ssh-key',
        state: stored && !outdated && !copy.settings_unreadable ? 'ok' : copy.storage ? 'wait' : 'todo',
        title: outdated
            ? 'Recovery file too old'
            : stored
              ? 'Recovery file downloaded'
              : copy.storage
                ? 'Never downloaded'
                : 'No recovery file yet',
        note: stored ? (
            <Time at={stored} mode="day" prefix={outdated ? 'Downloaded ' : 'On '} />
        ) : copy.storage ? (
            'Keep it away from the bucket'
        ) : (
            'You keep it yourself'
        ),
    };
}

/** What stands in the card. `now` tells how old the copy is. */
function wordsFor(copy: PanelCopyState, storage: StorageOption[], now: number): Words {
    const { last_good: good, downloaded_at: stored, file_outdated: outdated, problem, unknown, without } = copy;
    const bucket = copy.storage?.bucket ?? storage[0]?.bucket;
    const file = fileHalf(copy);
    const noWay: Half = {
        icon: 'logo',
        state: 'todo',
        title: copy.storage ? 'No way back yet' : 'No way back',
        note: 'Needs both',
    };
    const warning = copy.settings_unreadable
        ? 'Sokmo could not read its settings, so nobody knows whether the file is complete.'
        : '';
    const needsFile: Half = {
        icon: 'logo',
        state: 'wait',
        title: 'A new server',
        note: outdated ? 'Needs the new file' : 'Check the settings',
    };
    if (!copy.storage) {
        return {
            title: 'Sokmo has no copy of itself',
            text: 'If its server is lost, your sites go on, but nobody can manage them from here.',
            halves: [
                {
                    icon: 'storage',
                    state: 'todo',
                    title: 'No copy yet',
                    note: bucket ? `Goes to ${bucket}` : 'Needs a storage connection',
                },
                file,
                noWay,
            ],
        };
    }
    if (problem !== null) {
        const days = good ? Math.floor((now - Date.parse(good.at)) / DAY) : 0;
        return {
            title: !good
                ? 'Sokmo has no copy of itself yet'
                : without > 1
                  ? `No new copy of Sokmo for ${plural(without, 'night')}`
                  : unknown
                    ? 'Sokmo has no new good copy'
                    : 'The newest copy of Sokmo failed',
            text: warning ? `${problem} ${warning}` : problem,
            halves: [
                failedHalf(copy, bucket),
                file,
                !good || !stored
                    ? noWay
                    : outdated || warning
                      ? needsFile
                      : {
                            icon: 'logo',
                            state: 'wait',
                            title: days > 0 ? `Comes back ${plural(days, 'day')} old` : 'A new server',
                            note: (
                                <Time
                                    at={good.at}
                                    mode={days > 0 ? 'day' : 'near'}
                                    prefix={days > 0 ? 'As it was on ' : 'As it was '}
                                />
                            ),
                        },
            ],
        };
    }
    const copied = copyHalf(copy, bucket);
    if (outdated || warning) {
        return {
            title: outdated ? 'Your recovery file is too old' : 'Check your recovery file',
            text: [outdated && tooOld[outdated], warning].filter(Boolean).join(' '),
            halves: [copied, file, good && stored ? needsFile : noWay],
        };
    }
    if (stored && good) {
        return {
            title: 'Sokmo can come back',
            text: 'If its server is lost, a new one starts from these two. Look that you still have the file.',
            halves: [
                copied,
                file,
                {
                    icon: 'logo',
                    state: 'ok',
                    title: 'A new server',
                    note: `Starts with Sokmo ${good.release.replace(/^v/, '')}`,
                },
            ],
        };
    }
    return {
        title: !stored
            ? 'Almost safe: keep your recovery file'
            : unknown
              ? 'The state of the first copy is unknown'
              : 'Almost safe: the first copy is on its way',
        text: `Only this file opens the copies when Sokmo is gone.${stored ? ' Look that you have it.' : ''}`,
        halves: [copied, file, noWay],
    };
}

function Side({ half, endpoint, sign }: { half: Half; endpoint?: string; sign?: 'plus' | 'arrow' }) {
    return (
        <li className="contents">
            {sign && (
                <span
                    aria-hidden="true"
                    className="grid w-11 shrink-0 place-items-center text-fg-subtle @max-[44rem]:h-6 @min-[44rem]:w-6"
                >
                    {sign === 'plus' ? <Plus size={16} /> : <ArrowRight size={16} className="@max-[44rem]:rotate-90" />}
                </span>
            )}
            <span className="flex min-w-0 items-center gap-4 @min-[44rem]:flex-1">
                <StateTile state={half.state}>
                    {half.icon === 'logo' ? (
                        <span className={cn(half.state === 'todo' && 'opacity-45 grayscale')}>
                            <Logo size={20} wordmark={false} />
                        </span>
                    ) : half.icon === 'storage' ? (
                        <StorageMark endpoint={endpoint} />
                    ) : (
                        <Icon name={half.icon} size={20} />
                    )}
                </StateTile>
                <span className="flex min-w-0 flex-col gap-0.5">
                    <span className="text-[13px] leading-5 font-medium text-fg">{half.title}</span>
                    <span className="nums text-[12px] leading-4 [overflow-wrap:anywhere] text-fg-muted">
                        {half.note}
                    </span>
                </span>
            </span>
        </li>
    );
}

/** Which storage the copies go to, when there is more than one. */
function StorageDialog({
    open,
    onClose,
    storage,
    copy,
}: {
    open: boolean;
    onClose: () => void;
    storage: StorageOption[];
    copy: PanelCopyState;
}) {
    const form = useForm({ storage: '' });
    const chosen = storage.find((option) => option.id === (form.data.storage || copy.storage?.id)) ?? storage[0];
    const on = copy.storage !== null;

    function close() {
        form.reset();
        form.clearErrors();
        onClose();
    }

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        form.transform(() => ({ storage: chosen?.id }));
        form.put('/backups/panel', { preserveScroll: true, onSuccess: close });
    }

    return (
        <Dialog
            open={open}
            onClose={close}
            locked={form.processing}
            title={on ? 'Storage for the copies of Sokmo' : 'Copy Sokmo every night'}
            description={
                on
                    ? 'New copies go there. Then download the recovery file again: it names the storage.'
                    : 'Encrypted, and kept for 14 days. The first copy starts at once.'
            }
        >
            <form onSubmit={submit} noValidate className="flex flex-col gap-5">
                <Field
                    label="Storage connection"
                    hint={chosen && `Bucket ${chosen.bucket}`}
                    error={form.errors.storage}
                >
                    {({ id, describedBy, invalid }) => (
                        <Picker
                            label="Storage connection"
                            id={id}
                            describedBy={describedBy}
                            invalid={invalid}
                            value={chosen?.id ?? ''}
                            options={named(storage)}
                            onChange={(id) => form.setData('storage', id)}
                        />
                    )}
                </Field>
                <ActionBar cancel={close} busy={form.processing}>
                    <Button
                        type="submit"
                        variant="primary"
                        loading={form.processing}
                        loadingText="Saving"
                        disabled={on && chosen?.id === copy.storage?.id}
                    >
                        {on ? 'Use this storage' : 'Copy Sokmo every night'}
                    </Button>
                </ActionBar>
            </form>
        </Dialog>
    );
}

/** Whether Sokmo itself can come back: the copy, the file that opens it, and what they make together. */
export function PanelCopy({ copy, storage }: { copy: PanelCopyState; storage: StorageOption[] }) {
    const roomy = useRoomy();
    const now = useNow(60_000);
    const [choosing, setChoosing] = useState(false);
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);
    useLivePoll(copy.active, 5000, ['panel_copy'], 'pause');

    const { title, text, halves } = wordsFor(copy, storage, now);
    const [first, second, third] = halves;
    const quiet = panelIsSafe(copy);
    const wide = cn(!roomy && 'w-full');

    function send(method: 'put' | 'post') {
        router.visit('/backups/panel', {
            method,
            data: {},
            preserveScroll: true,
            onStart: () => {
                setBusy(true);
                setError(null);
            },
            onError: (errors) => setError(Object.values(errors)[0] ?? null),
            onFinish: () => setBusy(false),
        });
    }

    const needsDownload = !copy.downloaded_at || copy.file_outdated !== null;
    const file = (primary: boolean) => (
        <FileButton
            url="/backups/recovery-file"
            words={
                copy.file_outdated
                    ? 'Download the new file'
                    : copy.downloaded_at
                      ? 'Download the file again'
                      : 'Download the file'
            }
            missing="Couldn’t get the recovery file. Try again."
            primary={primary}
            reload={reload}
            className={wide}
        />
    );
    const button = (words: string, loadingText: string, method: 'put' | 'post') => (
        <Button
            size="sm"
            variant="primary"
            className={wide}
            loading={busy}
            loadingText={loadingText}
            onClick={() => send(method)}
        >
            {words}
        </Button>
    );
    let main: ReactNode;
    if (!copy.storage) {
        main =
            storage.length === 0 ? (
                <Button size="sm" variant="primary" href="/storage" className={wide}>
                    Open Storage
                </Button>
            ) : storage.length === 1 ? (
                button('Copy Sokmo every night', 'Turning on', 'put')
            ) : (
                <Button size="sm" variant="primary" className={wide} onClick={() => setChoosing(true)}>
                    Copy Sokmo every night
                </Button>
            );
    } else if (copy.problem !== null) {
        main = (
            <>
                {(needsDownload || copy.settings_unreadable) && file(false)}
                {button('Copy now', 'Starting', 'post')}
            </>
        );
    } else {
        main = file(needsDownload);
    }
    const action = (choose: () => void) => (
        <div className={cn('flex flex-col gap-2', roomy && 'items-end')}>
            <div className={cn('flex', roomy ? 'flex-wrap justify-end gap-2' : 'flex-col gap-3')}>
                {copy.storage && storage.length > 1 && (
                    <Button size="sm" variant="default" className={wide} onClick={choose}>
                        Change storage
                    </Button>
                )}
                {main}
            </div>
            <FormAlert messages={[error]} />
        </div>
    );
    const facts = (
        <div className="@container">
            <ul
                aria-label="What a new server needs"
                className="flex flex-col @min-[44rem]:flex-row @min-[44rem]:items-center @min-[44rem]:gap-4"
            >
                <Side half={first} endpoint={(copy.storage ?? storage[0])?.endpoint} />
                <Side half={second} sign="plus" />
                <Side half={third} sign="arrow" />
            </ul>
        </div>
    );
    const dialog = <StorageDialog open={choosing} onClose={() => setChoosing(false)} storage={storage} copy={copy} />;
    if (quiet && !roomy) {
        return (
            <>
                <FoldedCard
                    icon={Shield}
                    title={title}
                    line={
                        <>
                            <Time at={copy.last_good?.at} mode="near" prefix="Copied " />, file downloaded
                        </>
                    }
                    about={text}
                >
                    {(close) => (
                        <>
                            {facts}
                            <div className="mt-4">
                                {action(() => {
                                    // One sheet at a time.
                                    close();
                                    setChoosing(true);
                                })}
                            </div>
                        </>
                    )}
                </FoldedCard>
                {dialog}
            </>
        );
    }
    const nights = nightsShown(copy);
    return (
        <Card
            as="section"
            aria-labelledby="panel-copy-title"
            className={cn('@container flex flex-col', copy.problem !== null && 'border-danger-line')}
        >
            <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-3 px-4 py-4">
                <div className="flex min-w-0 flex-[1_1_18rem] flex-col gap-1" role="status">
                    <h2 id="panel-copy-title" className="text-answer text-pretty text-fg">
                        {title}
                    </h2>
                    <p className="text-[12.5px] leading-relaxed text-pretty [overflow-wrap:anywhere] text-fg-2">
                        {text}
                    </p>
                </div>
                {roomy && action(() => setChoosing(true))}
            </div>
            <div className="border-t border-line px-4 py-4">{facts}</div>
            {nights.length > 0 && (
                <div className="flex flex-wrap items-center gap-x-4 gap-y-2 border-t border-line px-4 py-3">
                    <h3 className="text-[12px] text-fg-muted">Last 14 nights</h3>
                    <NightRow states={nights} label="Copies of Sokmo in the last 14 nights" />
                    <NightLegend states={nights} className="@min-[44rem]:ml-auto" />
                </div>
            )}
            {!roomy && <div className="border-t border-line p-4">{action(() => setChoosing(true))}</div>}
            {dialog}
        </Card>
    );
}
