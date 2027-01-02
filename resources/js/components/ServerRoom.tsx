import { MeterBar } from '@/components/Meters';
import { formatBytes, formatMemory, timeAgo } from '@/lib/format';
import type { ServerOption } from '@/types/models';

/** The free memory and disk of a server in one line, or why Sokmo does not know. */
export function ServerRoom({ server }: { server: Pick<ServerOption, 'room' | 'read_at' | 'unreachable'> }) {
    const { room, read_at, unreachable } = server;
    if (unreachable || !room) {
        return (
            <span className="text-[11.5px] leading-4 text-fg-muted">
                {unreachable
                    ? 'Sokmo cannot reach it now'
                    : read_at
                      ? `Last reading ${timeAgo(read_at)}`
                      : 'No reading yet'}
            </span>
        );
    }
    return (
        <span className="grid grid-cols-2 gap-4 text-[11.5px] leading-4 text-fg-muted">
            {(
                [
                    ['Memory', room.memory, formatMemory],
                    ['Disk', room.disk, formatBytes],
                ] as const
            ).map(([label, space, format]) => (
                <span key={label} className="grid min-w-0 gap-1">
                    <span className="nums">
                        {space ? `${format(space.free_bytes)} ${label.toLowerCase()} free` : `${label} not measured`}
                    </span>
                    <MeterBar label={label} percent={space?.used_percent} />
                </span>
            ))}
        </span>
    );
}
