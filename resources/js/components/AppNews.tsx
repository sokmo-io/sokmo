import { Commit } from '@/components/Commit';
import { Button } from '@/components/Button';
import { Banner } from '@/components/FormAlert';
import { useRetry } from '@/components/php/useRetry';
import { Time } from '@/components/Time';
import { useRoomy } from '@/hooks/useWide';
import { formatList, plural } from '@/lib/format';
import { siteTabHref } from '@/lib/siteParts';
import { withoutWorkers } from '@/lib/queue';
import type { PublicId } from '@/types/models';
import type { AppNews as News, PhpLimit } from '@/types/pages';

/** Visitors got an error page because PHP ended their request. The PHP page has the value that decides it. */
export function RanOut({ siteId, limit: { of, count, last } }: { siteId: PublicId; limit: PhpLimit }) {
    const roomy = useRoomy();
    const requests = count === undefined ? 'Requests' : plural(count, 'request');
    const since = count === undefined ? ' since the values changed' : '';
    const visitors = count === 1 ? 'the visitor' : 'their visitors';
    return (
        <Banner
            tone="danger"
            folded
            title={!roomy && (of === 'memory' ? `${requests} ran out of memory` : `${requests} took too long`)}
            actions={
                <Button size="sm" variant="default" href={siteTabHref(siteId, 'php')}>
                    Open PHP
                </Button>
            }
        >
            {of === 'memory'
                ? `${requests} ran out of memory${since}, and ${visitors} got an error page. Last `
                : `${requests} took too long${since}, so PHP stopped ${count === 1 ? 'it' : 'them'} and ${visitors} got an error page. Last `}
            <Time at={last} />.
        </Banner>
    );
}

/** What the app asks for since its last deploy and the site does not give it. Sokmo changes nothing itself. */
export function AppNews({
    siteId,
    news,
    canManage,
    repo,
}: {
    repo?: string;
    siteId: PublicId;
    news: News;
    canManage: boolean;
}) {
    const { php, extensions, failing, queue, sha } = news;
    const commit = <Commit repo={repo} sha={sha} />;
    const add = extensions.flatMap(({ id }) => (id ? [id] : []));
    const names = formatList(extensions.map(({ name }) => name));
    const [first] = extensions;
    const [broken] = failing;
    const lost = formatList(failing.map(({ name }) => name));
    const { retry, sending, refused } = useRetry(siteId);
    // On a phone a banner is one row with a few words, and the sentence stands in its sheet.
    const roomy = useRoomy();
    const unseen = queue && !queue.waits_for_restart && withoutWorkers(queue.driver);
    const elsewhere = unseen || queue?.waits_for_restart;
    return (
        <>
            {broken && (
                <Banner
                    tone="danger"
                    folded
                    title={!roomy && `PHP does not load ${lost}`}
                    actions={
                        canManage && (
                            <Button
                                size="sm"
                                variant="default"
                                icon="refresh"
                                loading={sending.length > 0}
                                loadingText="Starting"
                                onClick={() => retry(failing.flatMap(({ id }) => (id ? [id] : [])))}
                            >
                                Try again
                            </Button>
                        )
                    }
                >
                    {failing.length === 1 && broken.by && broken.by !== 'composer.json' ? (
                        `PHP does not load the extension ${lost}, which the package ${broken.by} needs. `
                    ) : (
                        <>
                            PHP does not load the {failing.length > 1 ? 'extensions' : 'extension'} {lost}, which
                            release {commit} needs.{' '}
                        </>
                    )}
                    Parts of the app can fail.
                    {refused && (
                        <span role="alert" className="mt-0.5 block text-danger-fg">
                            {refused.why}
                        </span>
                    )}
                </Banner>
            )}
            {php && (
                <Banner
                    tone="warning"
                    folded
                    title={!roomy && `The app does not accept PHP ${php.runs}`}
                    actions={
                        <Button size="sm" variant="default" href={siteTabHref(siteId, 'php')}>
                            {php.suggested ? `Change to PHP ${php.suggested}` : 'Open PHP'}
                        </Button>
                    }
                >
                    {php.blocked_by ? (
                        <>
                            In release {commit} the package {php.blocked_by} does not accept PHP {php.runs}, which this
                            site runs.
                        </>
                    ) : (
                        <>
                            Release {commit} asks for {php.asked ? `PHP ${php.asked}` : 'another PHP version'}. This
                            site runs {php.runs}.
                        </>
                    )}
                </Banner>
            )}
            {first && (
                <Banner
                    tone="warning"
                    folded
                    title={!roomy && `The app needs ${names}`}
                    actions={
                        canManage &&
                        add.length > 0 && (
                            <Button
                                size="sm"
                                variant="default"
                                href={`${siteTabHref(siteId, 'php')}?add=${add.join(',')}`}
                            >
                                Add{' '}
                                {add.length > 1
                                    ? plural(add.length, 'extension')
                                    : extensions.find(({ id }) => id)?.name}
                            </Button>
                        )
                    }
                >
                    {extensions.length === 1 && first.by && first.by !== 'composer.json' ? (
                        <>
                            In release {commit} the package {first.by} needs the PHP extension {names}.{' '}
                        </>
                    ) : (
                        <>
                            Release {commit} needs the PHP {extensions.length > 1 ? 'extensions' : 'extension'} {names}
                            .{' '}
                        </>
                    )}
                    {add.length > 0
                        ? `This site does not have ${extensions.length > 1 ? 'them' : 'it'}.`
                        : `Sokmo does not offer ${extensions.length > 1 ? 'them' : 'it'}.`}
                </Banner>
            )}
            {queue && (
                <Banner
                    folded
                    title={!roomy && 'The app uses a queue now'}
                    actions={
                        <Button
                            size="sm"
                            variant="default"
                            href={siteTabHref(siteId, elsewhere ? 'environment' : 'queue')}
                        >
                            {elsewhere ? 'Open environment' : 'Open queue'}
                        </Button>
                    }
                >
                    Release {commit} began to use a queue.{' '}
                    {queue.waits_for_restart
                        ? 'QUEUE_CONNECTION has changed, and the app uses the new one after a restart or a deploy.'
                        : unseen
                          ? `QUEUE_CONNECTION is ${queue.driver}, so its jobs ${unseen}.`
                          : `${plural(queue.workers, 'worker')} ${queue.workers === 1 ? 'runs' : 'run'} its jobs.`}
                </Banner>
            )}
        </>
    );
}
