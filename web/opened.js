import {parseInvitation} from './invitation.js'

/** Reads the invitation in the address, which it leaves at once, so that neither a bookmark nor a shared screen keeps it. */
export function takeInvitation() {
    const invitation = parseInvitation(location.hash)
    if (invitation) history.replaceState(null, '', location.pathname + location.search)
    return invitation
}

/** What the page was opened with, taken before anything waits for the server. */
export const opened = takeInvitation()
