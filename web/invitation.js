/** The number and password in an invitation: a link of a server, alone or anywhere in a text. */
export function parseInvitation(text) {
    const [, address, number, password] =
        /(https?:\/\/[^\s#]+)?#(\d+)\.(\d{8})(?!\d)/.exec(text) || []
    // Nothing calls a number that the page cannot hold.
    if (!Number.isSafeInteger(Number(number))) return null
    return {
        number: Number(number),
        password,
        server: address && URL.canParse(address) ? new URL(address).host : null,
    }
}
