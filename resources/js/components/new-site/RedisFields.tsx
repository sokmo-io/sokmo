import { Card, CardBody, CardHeader } from '@/components/Card';
import { ChoiceRow } from '@/components/ChoiceRow';
import { ValidationMessage } from '@/components/Field';
import { Folder, Info } from '@/components/icons';
import { PartMark } from '@/components/icons/Chips';
import { newDatabaseNames } from '@/lib/databaseChoice';
import { horizonWords } from '@/lib/redis';
import type { NewSite } from './useNewSite';

/** Why Sokmo does not suggest what the code asks for. */
function memoryWords(memory: NewSite['redis']['memory'], server: string) {
    switch (memory) {
        case 'small':
            return `${server} has little memory, so look at it first. `;
        case 'unknown':
            return `Sokmo does not know yet how much memory ${server} has, so you decide. `;
        case 'enough':
            return null;
    }
}

/** Whether the site gets a Redis of its own. There is nothing else to say: Sokmo sets the rest. */
export function RedisFields({ site, className }: { site: NewSite; className?: string }) {
    const { redis, database, server, form, errors } = site;
    const kind = database.place === 'none' ? null : database.kind;
    const choose = (wish: boolean) => {
        form.clearErrors('redis');
        form.setData('redis', wish);
    };
    const group = { name: 'redis', barred: false };
    return (
        <Card as="section" aria-labelledby="redis-title" className={className}>
            <CardHeader id="redis-title" title="Redis" icon="layers" />
            <CardBody className="grid gap-3">
                <div
                    role="radiogroup"
                    aria-labelledby="redis-title"
                    aria-describedby="redis-about"
                    aria-invalid={Boolean(errors.redis) || undefined}
                    className="grid gap-2 sm:grid-cols-2 sm:gap-2.5"
                >
                    <ChoiceRow
                        {...group}
                        value="yes"
                        on={redis.chosen}
                        barred={redis.refusal !== null}
                        impossible={redis.refusal !== null}
                        suggested={redis.suggested}
                        mark={<PartMark part="redis" size={20} />}
                        title="With Redis"
                        onChoose={() => choose(true)}
                    >
                        {redis.refusal
                            ? 'Not possible yet.'
                            : `Cache and jobs are in memory${redis.limit ? `, up to ${redis.limit} MB` : ''}.`}
                    </ChoiceRow>
                    <ChoiceRow
                        {...group}
                        value="no"
                        on={!redis.chosen}
                        suggested={false}
                        mark={kind ? <PartMark part={kind} size={20} /> : <Folder size={20} />}
                        title="Without Redis"
                        onChoose={() => choose(false)}
                    >
                        {kind ? `Cache and jobs are in ${newDatabaseNames[kind]}.` : 'Nothing more to install.'}
                    </ChoiceRow>
                </div>
                {errors.redis && <ValidationMessage>{errors.redis}</ValidationMessage>}
                <p id="redis-about" className="text-[12.5px] leading-[18px] text-pretty text-fg-muted">
                    {redis.uses ? (
                        <>
                            Your app asks for Redis: <code>{redis.uses.value}</code> in {redis.uses.file}.{' '}
                            {!redis.refusal && server && memoryWords(redis.memory, server.name)}
                        </>
                    ) : (
                        'Redis is fast memory beside your app. '
                    )}
                    {redis.refusal
                        ? 'You can add it later.'
                        : 'Your code can keep anything there. You can also add it later.'}
                </p>
            </CardBody>
            {redis.refusal && <Line>{redis.refusal}</Line>}
            {redis.horizon && redis.chosen && <Line>{horizonWords(form.data, 'under Advanced')}</Line>}
            {redis.horizon && !redis.chosen && (
                <Line>Horizon works only with Redis. Without it, the workers of Sokmo do the jobs.</Line>
            )}
        </Card>
    );
}

function Line({ children }: { children: string }) {
    return (
        <p className="flex items-start gap-2.5 border-t border-line px-4 py-3 text-[12.5px] leading-[18px] text-fg-muted">
            <Info size={16} aria-hidden="true" className="mt-px shrink-0" />
            <span className="min-w-0 text-pretty [overflow-wrap:anywhere]">{children}</span>
        </p>
    );
}
