import { router } from '@inertiajs/react';
import { useState } from 'react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Banner } from '@/components/FormAlert';
import { PartMark } from '@/components/icons/Chips';
import { visitToast } from '@/components/Toast';
import { useLivePoll } from '@/hooks/useLivePoll';
import { cn } from '@/lib/cn';
import { composerStops, composerUsers, type ComposerStop } from '@/lib/serverComposer';
import type { ServerComposer as Composer, ServerDetail } from '@/types/models';

/** The Composer of the builds on a server: the one before, the one in use and the newest, on one line. */
export function ServerComposer({
    server,
    composer,
    canManage,
    silent,
}: {
    server: ServerDetail;
    composer: Composer;
    canManage: boolean;
    /** The server does not answer. */
    silent: boolean;
}) {
    const [sent, setSent] = useState<ComposerStop['is']>();
    const { changing, error } = composer;
    useLivePoll(changing !== null, 3000, ['composer']);
    const stops = composerStops(composer);
    const target = changing && composer[changing];

    function change({ is, version }: ComposerStop) {
        const toast = visitToast({
            loading: is === 'newest' ? 'Updating Composer…' : 'Going back…',
            failed: 'Couldn’t change Composer. Try again.',
        });
        router.put(
            `/servers/${server.id}/composer`,
            // The number, because somebody else can have gone back already.
            { version: is === 'newest' ? is : version },
            {
                preserveScroll: true,
                onStart: () => {
                    setSent(is);
                    toast.onStart();
                },
                onError: toast.onError,
                onFinish: () => {
                    setSent(undefined);
                    toast.onFinish();
                },
            },
        );
    }

    return (
        <Card as="section" aria-labelledby="composer-title">
            <CardHeader id="composer-title" title="Program for builds" icon="terminal" />
            {error && !changing && (
                <Banner tone="danger" title="The last change did not finish" className="mx-4 mb-3">
                    <span className="[overflow-wrap:anywhere]">{error}</span>
                </Banner>
            )}
            <div className="grid grid-cols-1 items-center gap-x-6 gap-y-4 border-t border-line p-4 xl:grid-cols-[230px_minmax(0,1fr)]">
                <div className="flex min-w-0 items-center gap-3">
                    <span
                        aria-hidden="true"
                        className="grid size-[34px] shrink-0 place-items-center rounded-lg border border-line-strong bg-raised"
                    >
                        <PartMark part="composer" size={26} />
                    </span>
                    <span className="min-w-0">
                        <span className="block text-[13px] leading-5 font-medium text-fg">Composer</span>
                        <span className="block text-[12px] leading-4 text-pretty [overflow-wrap:anywhere] text-fg-muted">
                            {composerUsers(composer.sites)}
                        </span>
                    </span>
                </div>
                <ol
                    className="flex flex-col-reverse xl:grid"
                    style={{ gridTemplateColumns: `repeat(${stops.length}, minmax(0, 1fr))` }}
                >
                    {stops.map((stop, index) => (
                        <Stop
                            key={stop.is}
                            stop={stop}
                            leads={index < stops.length - 1 ? stops[index + 1].is : null}
                            coming={changing === stop.is}
                            button={
                                canManage && !silent && stop.is !== 'now' ? (
                                    <Button
                                        size="sm"
                                        variant={stop.is === 'newest' ? 'primary' : 'default'}
                                        disabled={changing !== null || (sent !== undefined && sent !== stop.is)}
                                        loading={changing === stop.is || sent === stop.is}
                                        loadingText={stop.is === 'newest' ? 'Updating' : 'Going back'}
                                        onClick={() => change(stop)}
                                    >
                                        {stop.is === 'newest' ? 'Update' : 'Go back'}
                                    </Button>
                                ) : null
                            }
                        />
                    ))}
                </ol>
            </div>
            <p
                aria-live="polite"
                className="border-t border-line-muted px-4 py-3 text-[12.5px] leading-[18px] text-pretty text-fg-muted"
            >
                {target
                    ? `Changes to ${target} now. Running sites do not notice.`
                    : `Only builds use it. ${
                          silent && canManage && stops.length > 1
                              ? 'You can change it once the server answers again.'
                              : 'A change does not touch a running site.'
                      }`}
            </p>
        </Card>
    );
}

const dots: Record<ComposerStop['is'], string> = {
    before: 'border-line-strong text-fg-muted',
    now: 'border-success-line text-success-fg',
    newest: 'border-info-line text-info-fg',
};

function Stop({
    stop: { is, version, about },
    leads,
    coming,
    button,
}: {
    stop: ComposerStop;
    /** What the line after it leads to. */
    leads: ComposerStop['is'] | null;
    coming: boolean;
    button: React.ReactNode;
}) {
    return (
        <li className="relative flex min-h-12 min-w-0 items-center gap-3 xl:block xl:not-last:pr-6">
            <span
                aria-hidden="true"
                className={cn('grid size-[22px] shrink-0 place-items-center rounded-full border', dots[is])}
            >
                <i
                    className={cn(
                        'size-2 rounded-full',
                        is === 'now' ? 'bg-current' : 'border-2 border-current',
                        coming && 'motion-safe:animate-pulse',
                    )}
                />
            </span>
            {leads && (
                <i
                    aria-hidden="true"
                    className={cn(
                        'absolute bottom-[calc(50%+14px)] left-2.5 h-5 border-l-2 xl:top-2.5 xl:right-1.5 xl:bottom-auto xl:left-7 xl:h-0 xl:border-t-2 xl:border-l-0',
                        leads === 'newest' ? 'border-dashed border-info-line' : 'border-line-strong',
                    )}
                />
            )}
            <span className="flex min-w-0 flex-1 items-center gap-3 xl:mt-2">
                <span className="min-w-0">
                    <span
                        className={cn(
                            'nums block text-[13px] leading-[18px] font-medium',
                            is === 'before' ? 'text-fg-2' : 'text-fg',
                        )}
                    >
                        {version}
                    </span>
                    <span className="block text-[12px] leading-4 text-fg-muted">{about}</span>
                </span>
                {button && <span className="shrink-0 max-xl:ml-auto">{button}</span>}
            </span>
        </li>
    );
}
