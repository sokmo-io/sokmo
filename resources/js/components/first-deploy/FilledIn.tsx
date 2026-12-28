import { useId, useState } from 'react';

import { Button } from '@/components/Button';
import { Check, ChevronRight, Plus, type GlyphComponent } from '@/components/icons';
import { cn } from '@/lib/cn';
import { listPlaces, PLACES } from '@/lib/redis';
import { siteTabHref } from '@/lib/siteParts';
import type { BeforeFirstDeploy, SiteDetail } from '@/types/models';
import type { RedisPlace, RedisPlaces } from '@/types/redis';

type Line = [name: string, more: string];

/** Open until something of the team is live. Later it waits behind its name, for whoever wants to look again. */
export function FilledIn({
    site,
    before,
    keys,
    canManage,
}: {
    site: SiteDetail;
    before: BeforeFirstDeploy;
    /** The names in its environment. */
    keys: string[];
    canManage: boolean;
}) {
    const [open, setOpen] = useState(before.first_site);
    const id = useId();
    return (
        <div className="mt-1.5">
            <button
                type="button"
                aria-expanded={open}
                aria-controls={id}
                onClick={() => setOpen(!open)}
                className="-ml-1 flex min-h-7 items-center gap-1.5 rounded-md px-1 text-fg-2 hover:text-fg pointer-coarse:min-h-9"
            >
                <ChevronRight size={14} aria-hidden="true" className={cn('ui-chevron shrink-0', open && 'rotate-90')} />
                What is filled in?
            </button>
            {open && (
                <div id={id} className="mt-1.5 max-w-2xl overflow-hidden rounded-lg border border-line">
                    <div className="grid divide-line sm:grid-cols-2 sm:divide-x max-sm:divide-y">
                        <Side title="Sokmo did this" mark={Check} lines={done(site, before)} />
                        <Side title="You add, if your app uses it" mark={Plus} lines={yours(keys, before.app_key)} />
                    </div>
                    <div className="flex flex-wrap items-center justify-between gap-2 border-t border-line px-3 py-2">
                        <p className="min-w-0 flex-[1_1_16rem] text-pretty">
                            New app and not sure? Deploy first, and add a key later. Sokmo does not look at empty names
                            like APP_ or MAIL_ in .env.example.
                        </p>
                        {canManage && (
                            <Button size="sm" variant="default" href={`${siteTabHref(site.id, 'environment')}?paste=1`}>
                                Paste a .env
                            </Button>
                        )}
                    </div>
                </div>
            )}
        </div>
    );
}

/** Only what still has the value from Sokmo. */
function done(site: SiteDetail, { filled, app_key, in_database, in_redis }: BeforeFirstDeploy): Line[] {
    const has = (key: string) => filled.includes(key);
    const file = site.database_kind === 'sqlite';
    const lines: Array<Line | false> = [
        (has('DATABASE_URL') || has('DB_DATABASE')) && [
            'Database',
            file ? 'a file on the server' : 'address, user, password',
        ],
        has('APP_URL') && ['Web address', has('APP_DEBUG') ? 'and debug is off' : site.domain],
        ...(PLACES.some((place) => in_redis?.[place])
            ? withRedis(in_redis!, in_database, has)
            : [has('CACHE_STORE') && has('QUEUE_CONNECTION') && has('SESSION_DRIVER') && cacheAndQueue(in_database)]),
        ['App key', app_key ? 'the one you added' : 'a new one comes with the first deploy'],
    ];
    return lines.filter((line) => line !== false);
}

const cacheAndQueue = (database: boolean): Line =>
    database ? ['Cache and queue', 'in the database'] : ['Cache and sessions', 'in files'];

const settings: Record<RedisPlace, string> = {
    cache: 'CACHE_STORE',
    queue: 'QUEUE_CONNECTION',
    sessions: 'SESSION_DRIVER',
};

function withRedis(redis: RedisPlaces, database: boolean, has: (key: string) => boolean): Array<Line | false> {
    const rest = PLACES.filter((place) => !redis[place] && has(settings[place]));
    return [
        [listPlaces(PLACES.filter((place) => redis[place])), 'in Redis'],
        rest.length > 0 && [listPlaces(rest), database ? 'in the database' : 'in files'],
    ];
}

/** The usual ones, without those that are there already. */
function yours(keys: string[], appKey: boolean): Line[] {
    const usual: Array<[start: string, ...Line]> = [
        ['MAIL_', 'Mail', 'or no email goes out'],
        ['STRIPE_', 'Payments', 'like STRIPE_SECRET'],
        ['GOOGLE_', 'Google sign-in', 'like GOOGLE_CLIENT_SECRET'],
    ];
    const old: Line[] = appKey ? [] : [['The old APP_KEY', 'before the first deploy, if you move an app here']];
    const left = usual.filter(([start]) => !keys.some((key) => key.startsWith(start)));
    return [...old, ...left.map(([, name, more]): Line => [name, more])];
}

function Side({ title, mark: Mark, lines }: { title: string; mark: GlyphComponent; lines: Line[] }) {
    if (lines.length === 0) return null;
    return (
        <div className="min-w-0 px-3 py-2.5">
            <h4 className="mb-1 font-medium text-fg">{title}</h4>
            <ul className="grid gap-1">
                {lines.map(([name, more]) => (
                    <li key={name} className="flex gap-2">
                        <Mark size={14} aria-hidden="true" className="mt-[3px] shrink-0 text-fg-2" />
                        <span className="min-w-0">
                            <span className="text-fg-2">{name}</span>, {more}
                        </span>
                    </li>
                ))}
            </ul>
        </div>
    );
}
