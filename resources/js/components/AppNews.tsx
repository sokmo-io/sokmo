import { Button } from '@/components/Button';
import { Banner } from '@/components/FormAlert';
import { useRoomy } from '@/hooks/useWide';
import { plural } from '@/lib/format';
import { siteTabHref } from '@/lib/siteParts';
import type { PublicId } from '@/types/models';
import type { AppNews as News } from '@/types/pages';

/** What the app asks for since its last deploy and the site does not give it. Sokmo changes nothing itself. */
export function AppNews({ siteId, news }: { siteId: PublicId; news: News }) {
    const { php, queue, sha } = news;
    // On a phone a banner is one row with a few words, and the sentence stands in its sheet.
    const roomy = useRoomy();
    return (
        <>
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
                    {php.blocked_by
                        ? `In release ${sha} the package ${php.blocked_by} does not accept PHP ${php.runs}, which this site runs.`
                        : `Release ${sha} asks for ${php.asked ? `PHP ${php.asked}` : 'another PHP version'}. This site runs ${php.runs}.`}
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
                            href={siteTabHref(siteId, queue.sync ? 'environment' : 'queue')}
                        >
                            {queue.sync ? 'Open environment' : 'Open queue'}
                        </Button>
                    }
                >
                    {`Release ${sha} began to use a queue. `}
                    {queue.sync
                        ? 'QUEUE_CONNECTION is sync, so its jobs run inside the web requests.'
                        : `${plural(queue.workers, 'worker')} ${queue.workers === 1 ? 'runs' : 'run'} its jobs.`}
                </Banner>
            )}
        </>
    );
}
