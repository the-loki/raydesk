/**
 * Keeps the mouse inside the picture while the other computer only wants to know how far it moves.
 * The browser needs a click before it does so, and frees the mouse when Esc is pressed.
 */
export function mountMouse({video, on, isWanted, isMenuOpen, onEscape}) {
    // Whoever pressed Esc gets the mouse back with a click only.
    let isGivenUp = false
    let isReleased = false

    const isLocked = () => document.pointerLockElement === video
    const isHere = () => document.activeElement === video && isWanted() && !isMenuOpen()

    async function lock() {
        try {
            await video.requestPointerLock({unadjustedMovement: true})
        } catch {
            // Not every system can leave out its acceleration.
            await video.requestPointerLock()
        }
        // Meanwhile the menu may have opened or the session ended.
        if (!isHere()) update()
    }

    function update() {
        if (!isHere()) {
            isGivenUp = false
            if (isLocked()) {
                isReleased = true
                document.exitPointerLock()
            }
        } else if (!isLocked() && !isGivenUp) {
            lock().catch(() => {})
        }
    }

    on(document, 'pointerlockchange', () => {
        if (isLocked()) return
        const isOurs = isReleased
        isReleased = false
        if (isOurs || !document.hasFocus()) return
        // The browser keeps this key for itself, but a game waits for it.
        isGivenUp = true
        onEscape()
    })
    on(video, 'pointerdown', () => {
        isGivenUp = false
        update()
    })

    return {
        update,
        isLocked,
        isWanted: isHere,
        // A game would turn its view after the pointer on its way to the menu.
        isIdle: event => event.buttons === 0 && isWanted() && isMenuOpen(),
    }
}
