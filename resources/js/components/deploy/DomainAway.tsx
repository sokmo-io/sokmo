import { useEffect, useRef, useState } from 'react';

import { Button } from '@/components/Button';
import { Banner } from '@/components/FormAlert';
import { RecordsToAdd, useLookup, type Answer } from '@/components/SiteSource';

const isAway = (answer: Answer | null | undefined) => answer?.status === 'missing' || answer?.status === 'elsewhere';

/**
 * Before a deploy: the domain does not lead to the server yet, so the last check cannot pass. The panel answers
 * null when nobody can say where it leads, and then there is nothing to warn about.
 */
export function DomainAway({ site, shown }: { site: string; shown: boolean }) {
    const { data, loading, error, retry } = useLookup<Answer | null>(`/sites/${site}/deploy/domain`);
    const [warned, setWarned] = useState<Answer | null>(null);
    const away = isAway(data);
    if (data && away && data !== warned) setWarned(data);
    // Another domain is the main one since. What was wrong with the old one says nothing about it.
    else if (data && !away && warned && data.name !== warned.name) setWarned(null);
    // One record leads here and another one somewhere else.
    const partly = Boolean(data && away && data.wrong.length > 0 && data.wrong.length < data.addresses.length);
    const box = useRef<HTMLDivElement>(null);

    // People come back from the page of their DNS provider.
    useEffect(() => {
        if (!away) return;
        window.addEventListener('focus', retry);
        return () => window.removeEventListener('focus', retry);
    }, [away, retry]);

    // The optional record and one that is there already would only make the dialog longer.
    const needed = away ? (data?.records.filter((record) => !record.optional && !record.found) ?? []) : [];
    const right = Boolean(warned) && data?.status === 'matches';
    useEffect(() => {
        // The button that was pressed is gone.
        if (right && document.activeElement === document.body) box.current?.focus();
    }, [right]);

    const again = (
        <Button size="sm" variant="default" onClick={retry} loading={loading}>
            Check again
        </Button>
    );
    return (
        <div ref={box} role="status" tabIndex={-1} className="min-w-0 outline-none empty:hidden">
            {shown && warned && data && away && (
                <Banner tone="warning" actions={again}>
                    <p>
                        {partly ? (
                            <>
                                Some visitors of <span className="font-semibold">{data.name}</span> reach another
                                server, and the check at the end of the deploy can too.
                            </>
                        ) : (
                            <>
                                <span className="font-semibold">{data.name}</span>{' '}
                                {data.status === 'missing'
                                    ? 'has no DNS record yet'
                                    : 'does not lead to this server yet'}
                                , so the check at the end of the deploy can’t reach your app.
                            </>
                        )}
                        {data.status === 'elsewhere' && data.advice && ` ${data.advice}`}
                    </p>
                    {needed.length > 0 && <RecordsToAdd name={data.name} records={needed} />}
                </Banner>
            )}
            {shown && right && warned && (
                <Banner tone="success">
                    <span className="font-semibold">{warned.name}</span> leads to this server now.
                </Banner>
            )}
            {shown && warned && !away && !right && (!loading || error) && (
                <Banner actions={again}>
                    Sokmo can’t see where <span className="font-semibold">{warned.name}</span> leads now. You can deploy
                    all the same.
                </Banner>
            )}
        </div>
    );
}
