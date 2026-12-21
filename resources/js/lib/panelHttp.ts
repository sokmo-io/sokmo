import { HttpResponseError, type HttpRequestConfig } from '@inertiajs/core';
import { http } from '@inertiajs/react';

export function expiredPage(status: number, headers: Record<string, string>) {
    return (status === 403 || status === 419) && headers['x-csrf-error'] === 'token-mismatch';
}

export function promptReload() {
    if (window.confirm('This page has expired. Reload it now? Unsaved changes will be lost.')) {
        window.location.reload();
    }
}

export function responseStatus(error: unknown) {
    return error instanceof HttpResponseError ? error.response.status : undefined;
}

export async function panelJson<T>(config: HttpRequestConfig): Promise<T> {
    try {
        const response = await http.getClient().request({
            ...config,
            headers: { Accept: 'application/json', 'Cache-Control': 'no-cache', ...config.headers },
        });
        return JSON.parse(response.data) as T;
    } catch (error) {
        if (error instanceof HttpResponseError && expiredPage(error.response.status, error.response.headers)) {
            promptReload();
        }
        throw error;
    }
}
