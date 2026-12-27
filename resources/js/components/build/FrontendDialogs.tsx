import { useId } from 'react';

import { Button } from '@/components/Button';
import { ChoiceBadge } from '@/components/ChoiceBadge';
import { Dialog } from '@/components/Dialog';
import { PartMark, partName } from '@/components/icons/Chips';
import { VersionList } from '@/components/VersionList';
import { automaticManager, automaticNode, type FoundFrontend } from '@/lib/buildFrontend';
import { cn } from '@/lib/cn';
import type { PackageManager } from '@/lib/findings';

interface DialogProps<T> {
    frontend: FoundFrontend;
    /** Null follows the code. */
    value: T | null;
    onChange: (value: T | null) => void;
    open: boolean;
    onClose: () => void;
}

export function NodeDialog({ frontend, value, onChange, open, onClose }: DialogProps<string>) {
    const name = useId();
    return (
        <Dialog open={open} onClose={onClose} title="Node.js version" size="lg">
            <div className="flex flex-col gap-4">
                <Automatic
                    name={name}
                    on={value === null}
                    onChange={() => onChange(null)}
                    text={automaticNode(frontend)}
                />
                <VersionList
                    legend="Or stay with one"
                    name={name}
                    value={value}
                    options={frontend.node.lines.map(({ version, until }) => ({
                        value: version,
                        label: version,
                        until,
                    }))}
                    onChange={onChange}
                />
                <Foot onClose={onClose} />
            </div>
        </Dialog>
    );
}

export function ManagerDialog({ frontend, value, onChange, open, onClose }: DialogProps<PackageManager>) {
    const name = useId();
    return (
        <Dialog open={open} onClose={onClose} title="Package manager" size="md">
            <div className="flex flex-col gap-4">
                <Automatic
                    name={name}
                    on={value === null}
                    onChange={() => onChange(null)}
                    text={automaticManager(frontend, partName(frontend.manager.automatic))}
                />
                <fieldset>
                    <legend className="mb-1.5 text-[12.5px] font-medium text-fg">Or always use one</legend>
                    <div className="grid grid-cols-2 gap-2">
                        {frontend.managers.map(({ name: one }) => (
                            <label
                                key={one}
                                className={cn(
                                    choice,
                                    'min-h-11 gap-2.5 text-[13px] font-medium',
                                    value === one ? on : cn(off, 'text-fg-2'),
                                )}
                            >
                                <PartMark part={one} size={18} />
                                <span className="min-w-0 flex-1">{partName(one)}</span>
                                <input
                                    type="radio"
                                    name={name}
                                    value={one}
                                    checked={value === one}
                                    onChange={() => onChange(one)}
                                    className={radio}
                                />
                            </label>
                        ))}
                    </div>
                </fieldset>
                <Foot onClose={onClose} />
            </div>
        </Dialog>
    );
}

const choice =
    'flex cursor-pointer items-center rounded-lg border px-3 transition-[border-color,background-color] duration-150 has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-(--color-ring)';
const on = 'border-accent-fg bg-accent-muted text-fg';
const off = 'border-line hover:border-line-strong';
const radio = 'size-4 shrink-0 accent-accent-fg focus-visible:outline-none';

function Automatic({
    name,
    on: chosen,
    onChange,
    text,
}: {
    name: string;
    on: boolean;
    onChange: () => void;
    text: string;
}) {
    return (
        <label className={cn(choice, 'gap-3 py-2.5', chosen ? on : off)}>
            <input
                type="radio"
                name={name}
                value="automatic"
                checked={chosen}
                data-autofocus={chosen || undefined}
                onChange={onChange}
                className={radio}
            />
            <span className="min-w-0 flex-1">
                <span className="block text-[13px] leading-5 font-medium text-fg">Automatic</span>
                <span className="block text-[12px] leading-4 text-pretty [overflow-wrap:anywhere] text-fg-muted">
                    {text}
                </span>
            </span>
            <ChoiceBadge mark="suggested" />
        </label>
    );
}

function Foot({ onClose }: { onClose: () => void }) {
    return (
        <div className="flex items-center justify-between gap-3">
            <p className="text-[12px] leading-4 text-pretty text-fg-muted">
                The live site changes only when the next build works.
            </p>
            <Button onClick={onClose}>Done</Button>
        </div>
    );
}
