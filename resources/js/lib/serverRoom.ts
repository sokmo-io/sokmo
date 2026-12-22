import { formatMemory } from '@/lib/format';
import type { ServerOption } from '@/types/models';

/** From here on a server is too full to suggest. The bars turn red there too. */
const FULL = 90;

/**
 * The server with the most free memory, when there is a choice: at least two with a fresh reading
 * and room left, and one with more than the others. Without that Sokmo has no reason, so it suggests none.
 */
export function roomiest(servers: ServerOption[]): ServerOption | undefined {
    const fitting = servers.filter(
        ({ room }) => room?.memory && room.disk && room.memory.used_percent < FULL && room.disk.used_percent < FULL,
    );
    const free = (server: ServerOption) => server.room?.memory?.free_bytes ?? 0;
    const [best, next] = fitting.sort((a, b) => free(b) - free(a));
    // The same number on both rows is no reason to choose one.
    return next && formatMemory(free(best)) !== formatMemory(free(next)) ? best : undefined;
}
