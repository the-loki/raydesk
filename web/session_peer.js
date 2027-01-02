// Browsers mix both sides into one unless they say that they want them apart.
function withStereo(sdp) {
    const [, opus] = sdp.match(/^a=rtpmap:(\d+) opus\//m) ?? []
    return sdp.replace(new RegExp(`^(a=fmtp:${opus} .*?)\r?$`, 'm'), '$1;stereo=1\r')
}

// The media connection and data channels of one session, set up by the signalling messages.
export function createPeer({
    signal,
    on,
    ended,
    inputChannel,
    onOpening,
    onConnected,
    onFailed,
    onTrack,
    onReport,
    onFiles,
}) {
    let pc, control, pointer
    const candidates = []

    async function start(msg) {
        pc = new RTCPeerConnection({
            iceServers: msg.iceServers,
            iceTransportPolicy: msg.relay ? 'relay' : 'all',
            bundlePolicy: 'max-bundle',
        })
        pc.onicecandidate = ({candidate}) => {
            if (candidate && signal.readyState === WebSocket.OPEN) {
                signal.send(JSON.stringify({type: 'candidate', candidate}))
            }
        }
        pc.onconnectionstatechange = () => {
            if (ended.aborted) return
            if (pc.connectionState === 'failed') onFailed()
            if (pc.connectionState === 'connected') onConnected()
        }
        pc.ontrack = ({track, receiver}) => {
            if (ended.aborted) return
            if ('jitterBufferTarget' in receiver) receiver.jitterBufferTarget = 0
            if ('playoutDelayHint' in receiver) receiver.playoutDelayHint = 0
            onTrack(track)
        }
        pc.addTransceiver('video', {direction: 'recvonly'})
        pc.addTransceiver('audio', {direction: 'recvonly'})
        control = pc.createDataChannel('control')
        on(control, 'message', ({data}) => onReport(data))
        pointer = pc.createDataChannel('pointer', {ordered: false, maxRetransmits: 0})
        on(pointer, 'message', ({data}) => inputChannel.acknowledge(data))
        onFiles(pc.createDataChannel('files'))
        const offer = await pc.createOffer()
        offer.sdp = withStereo(offer.sdp)
        await pc.setLocalDescription(offer)
        if (ended.aborted) return
        signal.send(JSON.stringify(offer))
    }

    return {
        get control() {
            return control
        },
        get pointer() {
            return pointer
        },
        started: () => Boolean(pc),
        // Null until media is connected.
        stats: async () => (pc?.connectionState === 'connected' ? pc.getStats() : null),
        close: () => pc?.close(),
        async handle(msg) {
            if (ended.aborted) return
            if (msg.type === 'start' && !pc) {
                onOpening()
                await start(msg)
            } else if (msg.type === 'answer') {
                inputChannel.negotiate(msg)
                await pc.setRemoteDescription(msg)
                for (const c of candidates) await pc.addIceCandidate(c)
                candidates.length = 0
            } else if (msg.type === 'candidate') {
                if (pc?.remoteDescription) await pc.addIceCandidate(msg.candidate)
                else candidates.push(msg.candidate)
            }
        },
    }
}
