import {locale, t} from './i18n.js'

export async function api(path, data, method = data ? 'POST' : 'GET') {
    const response = await fetch('/api/' + path, {
        method,
        headers: {'Content-Type': 'application/json', 'Accept-Language': locale},
        body: data ? JSON.stringify(data) : undefined,
        // Refreshes wait for one another, so one that the network swallowed has to end.
        signal: path === 'session' ? AbortSignal.timeout(15000) : undefined,
    }).catch(() => {
        throw new Error(t('error.server.no_response'))
    })
    if (response.status === 204) return
    const result = await response.json().catch(error => {
        // Only an error page may lack JSON; half an answer must not pass for an empty profile.
        if (response.ok) throw error
        return {}
    })
    if (!response.ok) {
        const error = new Error(
            response.status === 401 && path === 'login'
                ? t('error.account.credentials')
                : result.error || t('error.server.retry')
        )
        error.status = response.status
        throw error
    }
    return result
}
