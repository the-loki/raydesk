import {svgEl} from './dom.js'

export function buildStageArt(artKey, uid) {
    const gId = 'stage-grad-' + uid
    const stops = {
        workstation: [
            ['0%', '#29395c'],
            ['55%', '#24314e'],
            ['100%', '#1e2840'],
        ],
        render: [
            ['0%', '#2c3760'],
            ['60%', '#25314f'],
            ['100%', '#1f2942'],
        ],
        creative: [
            ['0%', '#263a5c'],
            ['55%', '#233250'],
            ['100%', '#1e2942'],
        ],
        build: [
            ['0%', '#3e3631'],
            ['58%', '#2b2e40'],
            ['100%', '#22293c'],
        ],
        shader: [
            ['0%', '#2b3244'],
            ['100%', '#232a3a'],
        ],
        archive: [
            ['0%', '#2b3244'],
            ['100%', '#232a3a'],
        ],
    }[artKey] || [
        ['0%', '#2b3244'],
        ['100%', '#232a3a'],
    ]

    const grad = svgEl(
        'linearGradient',
        {id: gId, x1: 0, y1: 0, x2: 1, y2: 1},
        stops.map(([offset, color]) => svgEl('stop', {offset, 'stop-color': color}))
    )
    const root = svgEl(
        'svg',
        {
            class: 'stage-art',
            viewBox: '0 0 360 206',
            preserveAspectRatio: 'xMidYMid slice',
            'aria-hidden': 'true',
        },
        [svgEl('defs', {}, [grad]), svgEl('rect', {width: 360, height: 206, fill: `url(#${gId})`})]
    )

    if (artKey === 'workstation') {
        root.append(
            svgEl('circle', {cx: 290, cy: 40, r: 92, fill: '#526fe4', opacity: 0.16}),
            svgEl('circle', {cx: 62, cy: 172, r: 78, fill: '#2a92e9', opacity: 0.14}),
            svgEl('rect', {
                x: 26,
                y: 42,
                width: 194,
                height: 132,
                rx: 8,
                fill: '#253048',
                opacity: 0.88,
                stroke: '#ffffff',
                'stroke-opacity': 0.12,
            }),
            svgEl('rect', {x: 26, y: 42, width: 44, height: 132, rx: 8, fill: '#212b42', opacity: 0.9}),
            svgEl('g', {fill: '#8fa3c4', opacity: 0.48}, [
                svgEl('rect', {x: 36, y: 60, width: 24, height: 4, rx: 2}),
                svgEl('rect', {x: 36, y: 72, width: 18, height: 4, rx: 2}),
                svgEl('rect', {x: 36, y: 84, width: 22, height: 4, rx: 2, fill: '#a6c8ff', opacity: 0.86}),
                svgEl('rect', {x: 36, y: 96, width: 16, height: 4, rx: 2}),
            ]),
            svgEl('g', {opacity: 0.78}, [
                svgEl('rect', {x: 84, y: 60, width: 68, height: 4.5, rx: 2, fill: '#a6c8ff'}),
                svgEl('rect', {x: 84, y: 73, width: 96, height: 4.5, rx: 2, fill: '#5eead4', opacity: 0.78}),
                svgEl('rect', {x: 96, y: 86, width: 76, height: 4.5, rx: 2, fill: '#cbd6e8', opacity: 0.56}),
                svgEl('rect', {x: 96, y: 99, width: 54, height: 4.5, rx: 2, fill: '#7dd3fc', opacity: 0.68}),
                svgEl('rect', {x: 84, y: 112, width: 84, height: 4.5, rx: 2, fill: '#b2c1d8', opacity: 0.48}),
                svgEl('rect', {x: 84, y: 125, width: 62, height: 4.5, rx: 2, fill: '#a6c8ff', opacity: 0.66}),
            ]),
            svgEl('rect', {
                x: 232,
                y: 66,
                width: 104,
                height: 92,
                rx: 8,
                fill: '#253048',
                opacity: 0.86,
                stroke: '#ffffff',
                'stroke-opacity': 0.12,
            }),
            svgEl('polyline', {
                points: '244,136 262,126 280,130 298,112 316,116 326,102',
                fill: 'none',
                stroke: '#5eead4',
                'stroke-width': 2,
                opacity: 0.84,
            }),
            svgEl('rect', {x: 244, y: 82, width: 52, height: 4, rx: 2, fill: '#cbd6e8', opacity: 0.5}),
            svgEl('rect', {x: 244, y: 92, width: 38, height: 4, rx: 2, fill: '#a6c8ff', opacity: 0.62})
        )
    } else if (artKey === 'render') {
        root.append(
            svgEl('circle', {cx: 180, cy: 108, r: 84, fill: '#7754e6', opacity: 0.16}),
            svgEl('g', {stroke: '#a6c8ff', 'stroke-opacity': 0.28, fill: 'none'}, [
                svgEl('ellipse', {cx: 180, cy: 108, rx: 74, ry: 24}),
                svgEl('ellipse', {cx: 180, cy: 108, rx: 46, ry: 54}),
                svgEl('circle', {cx: 180, cy: 108, r: 54}),
                svgEl('line', {x1: 76, y1: 156, x2: 284, y2: 156, 'stroke-opacity': 0.22}),
                svgEl('line', {x1: 106, y1: 170, x2: 254, y2: 170, 'stroke-opacity': 0.16}),
            ]),
            svgEl('rect', {
                x: 26,
                y: 148,
                width: 84,
                height: 28,
                rx: 6,
                fill: '#253048',
                opacity: 0.84,
                stroke: '#ffffff',
                'stroke-opacity': 0.12,
            }),
            svgEl('rect', {x: 36, y: 160, width: 52, height: 5, rx: 2.5, fill: '#6394ff', opacity: 0.82})
        )
    } else if (artKey === 'creative') {
        root.append(
            svgEl('circle', {cx: 96, cy: 54, r: 86, fill: '#2a92e9', opacity: 0.16}),
            svgEl('rect', {
                x: 28,
                y: 46,
                width: 304,
                height: 82,
                rx: 8,
                fill: '#253048',
                opacity: 0.84,
                stroke: '#ffffff',
                'stroke-opacity': 0.12,
            }),
            svgEl('path', {
                d: 'M44,102 Q88,62 132,90 T220,82 T316,96',
                fill: 'none',
                stroke: '#5eead4',
                'stroke-width': 2,
                opacity: 0.78,
            }),
            svgEl('path', {
                d: 'M44,112 Q96,86 148,104 T252,96 T316,108',
                fill: 'none',
                stroke: '#a6c8ff',
                'stroke-width': 1.6,
                opacity: 0.64,
            }),
            svgEl('rect', {
                x: 28,
                y: 138,
                width: 304,
                height: 40,
                rx: 7,
                fill: '#253048',
                opacity: 0.88,
                stroke: '#ffffff',
                'stroke-opacity': 0.12,
            }),
            svgEl('rect', {x: 40, y: 148, width: 96, height: 7, rx: 3.5, fill: '#526fe4', opacity: 0.84}),
            svgEl('rect', {x: 142, y: 148, width: 76, height: 7, rx: 3.5, fill: '#5eead4', opacity: 0.74}),
            svgEl('rect', {x: 224, y: 148, width: 64, height: 7, rx: 3.5, fill: '#7dd3fc', opacity: 0.7}),
            svgEl('rect', {x: 40, y: 161, width: 144, height: 6, rx: 3, fill: '#8fa3c4', opacity: 0.48}),
            svgEl('rect', {x: 190, y: 161, width: 110, height: 6, rx: 3, fill: '#a6c8ff', opacity: 0.52})
        )
    } else if (artKey === 'build') {
        root.append(
            svgEl('circle', {cx: 272, cy: 54, r: 90, fill: '#fcd34d', opacity: 0.15}),
            svgEl('g', {fill: '#fcd34d', opacity: 0.4}, [
                svgEl('rect', {x: 38, y: 122, width: 18, height: 46, rx: 4}),
                svgEl('rect', {x: 66, y: 102, width: 18, height: 66, rx: 4, opacity: 0.52}),
                svgEl('rect', {x: 94, y: 84, width: 18, height: 84, rx: 4, opacity: 0.68}),
                svgEl('rect', {x: 122, y: 110, width: 18, height: 58, rx: 4}),
                svgEl('rect', {x: 150, y: 92, width: 18, height: 76, rx: 4, opacity: 0.58}),
            ]),
            svgEl('rect', {
                x: 194,
                y: 54,
                width: 134,
                height: 114,
                rx: 8,
                fill: '#252d42',
                opacity: 0.88,
                stroke: '#fcd34d',
                'stroke-opacity': 0.28,
            }),
            svgEl('rect', {x: 208, y: 72, width: 84, height: 5, rx: 2.5, fill: '#fcd34d', opacity: 0.8}),
            svgEl('rect', {x: 208, y: 86, width: 102, height: 4.5, rx: 2, fill: '#cbd6e8', opacity: 0.46}),
            svgEl('rect', {x: 208, y: 99, width: 76, height: 4.5, rx: 2, fill: '#b2c1d8', opacity: 0.4}),
            svgEl('rect', {x: 208, y: 124, width: 104, height: 8, rx: 4, fill: '#423827'}),
            svgEl('rect', {x: 208, y: 124, width: 74, height: 8, rx: 4, fill: '#fcd34d', opacity: 0.82})
        )
    } else if (artKey === 'shader') {
        root.append(
            svgEl('g', {stroke: '#b2c1d8', 'stroke-opacity': 0.26, fill: 'none', 'stroke-width': 1.4}, [
                svgEl('path', {d: 'M114,76 C142,76 142,108 170,108'}),
                svgEl('path', {d: 'M114,138 C142,138 142,108 170,108'}),
                svgEl('path', {d: 'M234,108 L266,108'}),
            ]),
            svgEl('g', {stroke: '#ffffff', 'stroke-opacity': 0.12, fill: '#253048', 'fill-opacity': 0.84}, [
                svgEl('rect', {x: 44, y: 58, width: 70, height: 36, rx: 6}),
                svgEl('rect', {x: 44, y: 120, width: 70, height: 36, rx: 6}),
                svgEl('rect', {x: 170, y: 88, width: 64, height: 40, rx: 6}),
                svgEl('rect', {x: 266, y: 84, width: 52, height: 48, rx: 6}),
            ])
        )
    } else {
        root.append(
            svgEl('g', {stroke: '#ffffff', 'stroke-opacity': 0.11, fill: '#253048', 'fill-opacity': 0.82}, [
                svgEl('rect', {x: 44, y: 54, width: 272, height: 28, rx: 6}),
                svgEl('rect', {x: 44, y: 92, width: 272, height: 28, rx: 6}),
                svgEl('rect', {x: 44, y: 130, width: 272, height: 28, rx: 6}),
            ]),
            svgEl('g', {fill: '#b2c1d8', opacity: 0.55}, [
                svgEl('circle', {cx: 62, cy: 68, r: 3.5}),
                svgEl('circle', {cx: 62, cy: 106, r: 3.5}),
                svgEl('circle', {cx: 62, cy: 144, r: 3.5}),
                svgEl('rect', {x: 78, y: 65, width: 96, height: 5, rx: 2.5}),
                svgEl('rect', {x: 78, y: 103, width: 124, height: 5, rx: 2.5}),
                svgEl('rect', {x: 78, y: 141, width: 78, height: 5, rx: 2.5}),
            ])
        )
    }
    return root
}
