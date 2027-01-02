/*
 * The open dialogs, the last one on top. Only that one is on the screen: a dialog that opens from another
 * takes its place as the next step, on the same dark layer (app.css), and closing it shows the other again.
 */
const open: HTMLElement[] = [];
const listeners = new Set<() => void>();

/** On a wide screen the next step is as wide as the one before, up to this. */
const WIDEST = 640;

function sync(): void {
    open.forEach((dialog, at) => {
        dialog.toggleAttribute('data-next-step', at > 0);
        dialog.toggleAttribute('data-behind', at < open.length - 1);
    });
    listeners.forEach((listener) => listener());
}

/** Call it before showModal(), so that a next step opens without the motion of a new dialog. */
export function enterDialog(dialog: HTMLElement): void {
    if (open.includes(dialog)) return;
    const width = open.at(-1)?.offsetWidth ?? 0;
    dialog.style.setProperty('--step-width', width && width <= WIDEST ? `${width}px` : '0px');
    open.push(dialog);
    sync();
}

export function leaveDialog(dialog: HTMLElement): void {
    const at = open.indexOf(dialog);
    if (at < 0) return;
    // It keeps its own mark while it leaves.
    open.splice(at, 1);
    sync();
}

export function subscribeDialogs(listener: () => void): () => void {
    listeners.add(listener);
    return () => void listeners.delete(listener);
}

/** The dialog on the screen. What is outside of it cannot be pressed or read aloud. */
export const topDialog = () => open.at(-1) ?? null;

/** Whether this dialog opened from another one that is still there. */
export function isNextStep(dialog: HTMLElement | null): boolean {
    return dialog !== null && open.indexOf(dialog) > 0;
}
