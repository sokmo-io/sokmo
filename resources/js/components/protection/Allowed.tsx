import { useState } from 'react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { FormAlert } from '@/components/FormAlert';
import { CircleCheck } from '@/components/icons';
import { ShortList } from '@/components/ShortList';
import type { ProtectionSave } from '@/hooks/useProtection';
import { formatDate } from '@/lib/format';
import type { ProtectionAllowed } from '@/types/models';

/** More than this would make the column beside the numbers longer than they are. */
const SHOWN = 4;

function nameOf({ what, check, value }: ProtectionAllowed): string {
    if (what !== 'pages') return value ?? "A visitor's address";
    return check === 'wordpress' ? 'WordPress pages' : 'Database tools';
}

function effectOf({ what, check }: ProtectionAllowed): string {
    if (what === 'pages') return 'Your app answers them.';
    if (what === 'path') return check === 'uploads' ? 'Takes scripts too.' : 'No limit for this page.';
    return check === 'sign_in' ? 'No sign-in limit.' : 'No limit for the whole site.';
}

/** Whom or what a check lets through, with a way back. */
export function Allowed({
    allowed,
    save,
    canManage,
}: {
    allowed: ProtectionAllowed[];
    save: ProtectionSave;
    canManage: boolean;
}) {
    const [all, setAll] = useState(false);
    const many = allowed.length > SHOWN + 1;
    const row = (one: ProtectionAllowed) => {
        const name = nameOf(one);
        return (
            <li key={one.id} className="flex flex-wrap items-center gap-x-3 gap-y-2.5 px-4 py-2.5">
                <div className="min-w-0 flex-1">
                    <p
                        className={
                            one.what === 'pages' || one.value === null
                                ? 'text-[13px] leading-5'
                                : 'font-mono text-[12.5px] leading-5 [overflow-wrap:anywhere]'
                        }
                    >
                        {name}
                    </p>
                    <p className="text-[12px] leading-4 text-pretty text-fg-muted">
                        {effectOf(one)} {one.by ? `By ${one.by}, ` : 'Since '}
                        {formatDate(one.at)}
                    </p>
                </div>
                {canManage && (
                    <Button
                        size="sm"
                        variant="default"
                        disabled={save.busy && save.pending?.undo !== one.id}
                        loading={save.pending?.undo === one.id}
                        onClick={() => save.undo(one.id)}
                    >
                        Undo<span className="sr-only"> {name}</span>
                    </Button>
                )}
                <FormAlert className="shrink-0 basis-full" messages={save.refusedAt('allowed', one.id)} />
            </li>
        );
    };
    return (
        <>
            <Card as="section" aria-labelledby="protection-allowed">
                <CardHeader id="protection-allowed" title="Allowed" icon={CircleCheck} />
                <ul className="divide-y divide-line-muted border-t border-line-muted">
                    {(many ? allowed.slice(0, SHOWN) : allowed).map(row)}
                </ul>
                {many && (
                    <div className="border-t border-line-muted px-[5px] py-2">
                        <Button size="sm" variant="invisible" aria-haspopup="dialog" onClick={() => setAll(true)}>
                            Show all {allowed.length}
                        </Button>
                    </div>
                )}
            </Card>
            <Dialog
                open={all}
                onClose={() => setAll(false)}
                title="Allowed"
                description="At most 50 for one site."
                closeButton
                className="w-[min(480px,calc(100vw-2rem))]"
            >
                <div className="-mx-4 sm:-mx-5">
                    <ShortList
                        rows={allowed}
                        noun="entry"
                        nouns="entries"
                        label="Allowed"
                        placeholder="Find an address or a page"
                        textOf={(one) => [nameOf(one), one.by ?? '']}
                        className="divide-y divide-line-muted border-t border-line-muted"
                    >
                        {row}
                    </ShortList>
                </div>
            </Dialog>
        </>
    );
}
