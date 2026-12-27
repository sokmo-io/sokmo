import { Link } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import { Button } from '@/components/Button';
import { Plus } from '@/components/icons';
import { useLookup } from '@/components/SiteSource';
import type { StepState } from '@/components/Steps';
import { formatNumber, plural } from '@/lib/format';
import { siteTabHref } from '@/lib/siteParts';
import type { BeforeFirstDeploy, SiteDetail } from '@/types/models';

import { FilledIn } from './FilledIn';
import { Step } from './Step';

interface EnvironmentStepProps {
    site: SiteDetail;
    /** The names in its environment. */
    keys: string[];
    before?: BeforeFirstDeploy | null;
    canManage: boolean;
    onEnvironment: () => void;
}

/** What the app gets from Sokmo, and what only its owner knows. */
export function EnvironmentStep({ site, keys, before, canManage, onEnvironment }: EnvironmentStepProps) {
    const asked = useAsked(canManage ? site.id : null);
    const filled = before?.filled.length ?? 0;
    return (
        <Step
            state={stateOf(site, filled > 0 && asked.names?.length === 0)}
            title="Environment"
            action={
                canManage && (
                    <Button size="sm" variant="default" onClick={onEnvironment}>
                        Open environment
                    </Button>
                )
            }
        >
            {site.environment_status === 'failed' &&
                'The last change did not reach the server. Open the environment to try again. '}
            {filled > 0
                ? `Sokmo filled in ${plural(filled, 'key')} for you. `
                : keys.length > 0 && `${plural(keys.length, 'key')} set. `}
            {canManage ? <Rest {...asked} siteId={site.id} filled={filled > 0} /> : UNKNOWN}
            {before && filled > 0 && <FilledIn site={site} before={before} keys={keys} canManage={canManage} />}
        </Step>
    );
}

/** A change that the server does not have yet is not done. */
function stateOf(site: SiteDetail, nothingLeft: boolean): StepState {
    if (site.environment_status === 'failed') return 'failed';
    return nothingLeft && site.environment_status !== 'pending' ? 'ok' : 'pending';
}

/** What `.env.example` has without a value and the site does not have. No names without such a file. */
interface AskedNames {
    names: string[] | null;
    more: number;
}

const UNKNOWN = 'Add what your app needs, like mail or payment keys. Sokmo can’t know which ones are missing.';

/** Longer than the panel waits for GitHub. */
const WAIT = 12_000;

interface Asked {
    names: string[] | null;
    more: number;
    reading: boolean;
}

function useAsked(siteId: string | null): Asked {
    const [late, setLate] = useState(false);
    const url = siteId && !late ? `/sites/${siteId}/environment/asked` : null;
    const { data, loading } = useLookup<AskedNames>(url);
    useEffect(() => {
        if (!loading) return;
        const timer = window.setTimeout(() => setLate(true), WAIT);
        return () => window.clearTimeout(timer);
    }, [loading]);
    return { names: data?.names ?? null, more: data?.more ?? 0, reading: loading };
}

/** A value can also have a default in the code, so no name is called missing. */
function Rest({ siteId, filled, names, more, reading }: Asked & { siteId: string; filled: boolean }) {
    if (reading) return 'Reading .env.example…';
    if (!names) return UNKNOWN;
    if (names.length === 0)
        return filled ? 'No need to copy .env.example.' : 'Sokmo found no other empty key in .env.example.';
    return (
        <>
            {names.length === 1 ? 'Add this one too, if your app needs it:' : 'Add these too, if your app needs them:'}
            <ul
                aria-label="Keys to add"
                className="mt-2 flex flex-wrap items-center gap-1.5 pointer-coarse:mb-1 pointer-coarse:gap-y-3"
            >
                {names.map((name) => (
                    <li key={name} className="max-w-full min-w-0">
                        <Link
                            href={`${siteTabHref(siteId, 'environment')}?key=${name}`}
                            aria-label={`Add ${name}`}
                            className="ui-press flex min-h-[26px] items-center gap-1.5 rounded-md border border-line-strong/70 bg-subtle py-1 pr-2.5 pl-2 font-mono text-[11.5px] leading-4 text-fg hover:border-line-strong hover:bg-raised pointer-coarse:min-h-8! light:bg-panel light:hover:bg-subtle"
                        >
                            <Plus size={14} className="shrink-0 text-fg-2" />
                            <span className="min-w-0">{name}</span>
                        </Link>
                    </li>
                ))}
                {more > 0 && <li className="px-1">and {formatNumber(more)} more</li>}
            </ul>
        </>
    );
}
