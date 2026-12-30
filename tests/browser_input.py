"""Keyboard and pointer input over a link that loses, delays and reorders messages."""
from harness import check_drag, check_final_pointer, check_wheel, wait_for


def hold_pointer(page, types):
    # Later positions can arrive before an action and all its redundant copies.
    page.evaluate("""types => {
        const send = RTCDataChannel.prototype.send
        const held = []
        RTCDataChannel.prototype.send = function(data) {
            if (typeof data === 'string' && ['control','pointer'].includes(this.label)) {
                const event = JSON.parse(data)
                const type = (event.input || event).type
                if (types.includes(type)) {
                    held.push(()=>send.call(this,data))
                    return
                }
                if (type === 'move' && !held.length) return
            }
            return send.call(this,data)
        }
        window.heldPointer = () => held.length
        window.flushPointer = () => {
            RTCDataChannel.prototype.send = send
            for (const release of held) release()
            return held.length
        }
    }""",types)


def delayed_input(page, work):
    # Lose the first copies, reorder and duplicate retries, then release the originals.
    page.locator("video").focus()
    page.evaluate("""() => {
        const send = RTCDataChannel.prototype.send
        const reliable = [], copies = [], pressedAt = []
        RTCDataChannel.prototype.send = function(data) {
            if (typeof data === 'string' && this.label === 'control' && JSON.parse(data).code === 'KeyT') {
                reliable.push(()=>send.call(this,data))
                return
            }
            if (typeof data === 'string' && this.label === 'pointer' && JSON.parse(data).input?.code === 'KeyT') {
                if (JSON.parse(data).input.down) pressedAt.push(performance.now())
                copies.push(()=>send.call(this,data))
                if (copies.length === 4) for (const i of [3,2,2,3]) copies[i]()
                return
            }
            return send.call(this,data)
        }
        window.releaseKeys = () => {
            RTCDataChannel.prototype.send = send
            reliable.forEach(f=>f())
            return [reliable.length,copies.length,pressedAt[1]-pressedAt[0]]
        }
    }""")
    page.keyboard.press("t")
    typed = work / "typed"
    wait_for(typed.exists, 2)
    page.wait_for_timeout(320)
    down_up, count, retry_ms = page.evaluate("window.releaseKeys()")
    assert (down_up,count) == (2,4), "Copies did not stop after acknowledgement"
    assert 0 < retry_ms < 80, f"Slow retry after a lost input copy: {retry_ms:.1f} ms"
    page.wait_for_timeout(250)
    assert typed.read_text() == "t"
    print(f"Lost key retried in {retry_ms:.1f} ms, delivered once in order and stopped after acknowledgement.")


def lost_final_move(page):
    box=page.locator("video").bounding_box()
    y=box["y"]+box["height"]/2
    center=box["x"]+box["width"]/2
    delta=min(box["width"],box["height"]*4/3)/4
    page.mouse.move(center-delta,y)
    check_final_pointer(None,200)
    page.evaluate("""() => {
        const send = RTCDataChannel.prototype.send
        const moves = []
        RTCDataChannel.prototype.send = function(data) {
            if (this.label === 'pointer' && typeof data === 'string') {
                const event = JSON.parse(data)
                const move = event.input || event
                if (move.type === 'move' && move.x > 40000) {
                    moves.push(data)
                    if (moves.length < 3) return
                }
            }
            return send.call(this,data)
        }
        window.restoreMotion = () => {
            RTCDataChannel.prototype.send = send
            return [moves.length, new Set(moves).size]
        }
    }""")
    page.mouse.move(center+delta,y)
    check_final_pointer(None)
    page.wait_for_timeout(850)
    assert page.evaluate("restoreMotion()")==[4,1]
    print("Final cursor position arrived after two lost datagrams, then retries stopped.")


def delayed_drag(page,work):
    hold_pointer(page,["button"])
    log=work/"buttons"
    log.write_text("")
    box=page.locator("video").bounding_box()
    y=box["y"]+box["height"]/2
    center=box["x"]+box["width"]/2
    delta=min(box["width"],box["height"]*4/3)/4
    page.mouse.move(center-delta,y)
    page.mouse.down()
    page.mouse.move(center,y)
    page.mouse.up()
    page.mouse.move(center+delta,y)
    page.wait_for_timeout(120)
    assert page.evaluate("window.flushPointer()")>=4
    check_drag(work)


def delayed_wheel(page,work):
    hold_pointer(page,["wheel","wheelAt"])
    (work/"buttons").write_text("")
    box=page.locator("video").bounding_box()
    y=box["y"]+box["height"]/2
    center=box["x"]+box["width"]/2
    delta=min(box["width"],box["height"]*4/3)/4
    page.mouse.move(center-delta,y)
    page.mouse.wheel(0,80)
    page.wait_for_function("heldPointer() > 0",timeout=2000)
    page.mouse.move(center+delta,y)
    page.wait_for_timeout(120)
    assert page.evaluate("window.flushPointer()")>=2
    check_wheel(work,200)
    log=work/"buttons"
    log.write_text("")
    page.locator("video").evaluate("""(video,[clientX,clientY]) => {
        const roll = (deltaMode,deltaY) => video.dispatchEvent(new WheelEvent("wheel", {
            clientX, clientY, deltaMode, deltaY, cancelable:true
        }))
        for(let i=0;i<10;i++) roll(WheelEvent.DOM_DELTA_PIXEL,8)
        roll(WheelEvent.DOM_DELTA_LINE,6)
    }""",[center+delta,y])
    wait_for(lambda:len(log.read_text().splitlines())>=3,2)
    page.wait_for_timeout(120)
    assert len(log.read_text().splitlines())==3,log.read_text()
    print("Fine pixel scrolling and multi-line wheel events produced three ticks.")


def letterbox(page,work):
    box=page.locator("video").bounding_box()
    assert box["width"] > box["height"]*4/3+40
    x=box["x"]+box["width"]/2
    y=box["y"]+box["height"]/2
    bar=box["x"]+10
    log=work/"buttons"
    log.write_text("")
    page.mouse.click(bar,y)
    page.mouse.wheel(0,80)
    page.mouse.move(x,y)
    page.mouse.down()
    page.mouse.move(bar,y)
    page.mouse.up()
    page.wait_for_timeout(200)
    events=log.read_text().splitlines()
    assert len(events)==2,events
    assert events[0].startswith("ButtonPress 400 ") and events[1].startswith("ButtonRelease 0 "),events
    print("Clicks and scrolling in the margin did nothing, a drag ending outside released at the edge.")
    log.write_text("")
    page.mouse.move(x,y)
    page.mouse.down(button="left")
    page.mouse.down(button="right")
    page.mouse.up(button="left")
    page.mouse.up(button="right")
    page.wait_for_timeout(180)
    edges=[e.split()[0] for e in log.read_text().splitlines()]
    assert edges==["ButtonPress","ButtonPress","ButtonRelease","ButtonRelease"],edges
    print("Both buttons released after a chorded click.")
