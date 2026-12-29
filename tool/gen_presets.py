# Writes the brush preset tables for Rust (mpaint-core) and Dart (flutter/mpaint)
# from the one list below, so the two never drift. Run from the repository root,
# then cargo fmt and dart format.
base = dict(radius=4, hardness=0.8, flow=1, opacity=1, spacing=0.1, size_min=1, size_gamma=1,
            flow_min=1, flow_gamma=1, smoothing=0.2, angle=0, roundness=1, tilt_shape=0, grain=0,
            grain_scale=1, scatter=0, count=1, size_jitter=0, flow_jitter=0, angle_jitter=0,
            follow_direction=0, lightness_jitter=0, hue_jitter=0, saturation_jitter=0, speed_size=0,
            speed_flow=0)
P = [
 # id, Rust name, dart name, label, category, values
 (0,'Pencil','pencil','Pencil','Sketching',dict(radius=3,hardness=0.8,flow=0.8,spacing=0.12,size_min=0.35,flow_min=0.25,flow_gamma=1.3,smoothing=0.15,tilt_shape=0.6,grain=0.45)),
 (1,'Ink','ink','Ink pen','Inking',dict(radius=6,hardness=1,flow=1,spacing=0.08,size_min=0.1,size_gamma=1.2,smoothing=0.35,speed_size=0.25)),
 (2,'Airbrush','airbrush','Airbrush','Airbrush',dict(radius=40,hardness=0,flow=0.06,spacing=0.06,size_min=0.8,flow_min=0,flow_gamma=1.5,smoothing=0.25)),
 (3,'Charcoal','charcoal','Charcoal','Texture',dict(radius=14,hardness=0.55,flow=0.55,spacing=0.1,size_min=0.5,flow_min=0.15,flow_gamma=1.2,smoothing=0.1,roundness=0.7,tilt_shape=0.5,grain=0.9,grain_scale=1.5)),
 (4,'HardPencil','hardPencil','Hard pencil','Sketching',dict(radius=2,hardness=0.9,flow=0.55,spacing=0.12,size_min=0.6,flow_min=0.2,flow_gamma=1.2,smoothing=0.15,tilt_shape=0.4,grain=0.3)),
 (5,'SoftPencil','softPencil','Soft pencil','Sketching',dict(radius=5,hardness=0.6,flow=0.85,spacing=0.1,size_min=0.3,flow_min=0.2,flow_gamma=1.1,smoothing=0.12,tilt_shape=0.8,grain=0.65,grain_scale=1.2)),
 (6,'TechnicalPen','technicalPen','Technical pen','Inking',dict(radius=2.5,hardness=1,flow=1,spacing=0.06,size_min=0.9,smoothing=0.4)),
 (7,'BrushPen','brushPen','Brush pen','Inking',dict(radius=9,hardness=0.95,flow=1,spacing=0.05,size_min=0.05,size_gamma=1.6,smoothing=0.45,roundness=0.75,follow_direction=0.6,speed_size=0.4)),
 (8,'Marker','marker','Marker','Inking',dict(radius=12,hardness=0.85,flow=0.3,opacity=0.75,spacing=0.06,size_min=0.9,smoothing=0.3,angle=0.6,roundness=0.45)),
 (9,'Fineliner','fineliner','Fineliner','Inking',dict(radius=1.4,hardness=1,flow=1,spacing=0.08,size_min=0.85,smoothing=0.3)),
 (10,'Calligraphy','calligraphy','Calligraphy nib','Inking',dict(radius=10,hardness=0.95,flow=1,spacing=0.04,size_min=0.55,smoothing=0.3,angle=0.785,roundness=0.12,speed_size=0.15)),
 (11,'RoundBrush','roundBrush','Round brush','Painting',dict(radius=18,hardness=0.7,flow=0.9,spacing=0.08,size_min=0.2,flow_min=0.5,smoothing=0.25,speed_size=0.2,speed_flow=0.15)),
 (12,'FlatBrush','flatBrush','Flat brush','Painting',dict(radius=20,hardness=0.75,flow=0.85,spacing=0.06,size_min=0.6,flow_min=0.4,smoothing=0.25,roundness=0.25,follow_direction=1,angle=1.571)),
 (13,'Gouache','gouache','Gouache','Painting',dict(radius=22,hardness=0.85,flow=0.95,spacing=0.07,size_min=0.4,flow_min=0.6,smoothing=0.2,roundness=0.8,grain=0.25,grain_scale=2,size_jitter=0.05)),
 (14,'Watercolour','watercolour','Watercolour','Painting',dict(radius=28,hardness=0.35,flow=0.16,opacity=0.75,spacing=0.05,size_min=0.5,flow_min=0.4,smoothing=0.3,roundness=0.85,grain=0.5,grain_scale=3,size_jitter=0.08,lightness_jitter=0.08,hue_jitter=0.02,saturation_jitter=0.1,speed_flow=0.3)),
 (15,'Oil','oil','Oil paint','Painting',dict(radius=24,hardness=0.6,flow=1,spacing=0.06,size_min=0.5,flow_min=0.7,smoothing=0.2,roundness=0.6,follow_direction=0.8,grain=0.3,grain_scale=2,size_jitter=0.1)),
 (16,'HardAirbrush','hardAirbrush','Hard airbrush','Airbrush',dict(radius=25,hardness=0.6,flow=0.1,spacing=0.06,size_min=0.8,flow_min=0,flow_gamma=1.3,smoothing=0.25)),
 (17,'Spray','spray','Spray paint','Airbrush',dict(radius=1.6,hardness=0.9,flow=0.85,spacing=1.2,size_min=1,flow_min=0.3,smoothing=0.2,scatter=16,count=14,size_jitter=0.5,flow_jitter=0.4)),
 (18,'Chalk','chalk','Chalk','Texture',dict(radius=12,hardness=0.7,flow=0.7,spacing=0.08,size_min=0.5,flow_min=0.3,smoothing=0.1,roundness=0.6,tilt_shape=0.7,grain=1,grain_scale=2.5,scatter=0.1)),
 (19,'Pastel','pastel','Soft pastel','Texture',dict(radius=16,hardness=0.4,flow=0.5,spacing=0.08,size_min=0.5,flow_min=0.3,smoothing=0.1,roundness=0.8,tilt_shape=0.5,grain=0.8,grain_scale=2,size_jitter=0.15)),
 (20,'Crayon','crayon','Crayon','Texture',dict(radius=6,hardness=0.6,flow=0.85,spacing=0.1,size_min=0.6,flow_min=0.4,smoothing=0.1,tilt_shape=0.4,grain=0.95,grain_scale=1)),
 (21,'Stipple','stipple','Stipple','Texture',dict(radius=2,hardness=0.9,flow=1,spacing=2,size_min=0.7,smoothing=0.1,scatter=4,count=3,size_jitter=0.6)),
 (22,'Splatter','splatter','Splatter','Texture',dict(radius=4,hardness=0.85,flow=0.9,spacing=2.5,size_min=0.6,smoothing=0.1,scatter=6,count=3,size_jitter=0.9,flow_jitter=0.3)),
 (23,'Grass','grass','Grass','Texture',dict(radius=11,hardness=0.8,flow=0.9,spacing=0.5,size_min=0.6,smoothing=0.1,angle=1.571,roundness=0.1,scatter=1.5,count=3,size_jitter=0.5,angle_jitter=0.12,lightness_jitter=0.3,hue_jitter=0.04,saturation_jitter=0.15)),
 (24,'MechanicalPencil','mechanicalPencil','Mechanical pencil','Sketching',dict(radius=1.5,hardness=0.95,flow=0.7,spacing=0.12,size_min=0.85,flow_min=0.3,flow_gamma=1.2,smoothing=0.15,grain=0.25)),
 (25,'Graphite','graphite','Graphite stick','Sketching',dict(radius=9,hardness=0.55,flow=0.7,spacing=0.1,size_min=0.4,flow_min=0.15,flow_gamma=1.3,smoothing=0.1,roundness=0.5,tilt_shape=1,grain=0.75,grain_scale=1.3)),
 (26,'ColouredPencil','colouredPencil','Coloured pencil','Sketching',dict(radius=3.5,hardness=0.75,flow=0.7,spacing=0.1,size_min=0.5,flow_min=0.25,flow_gamma=1.2,smoothing=0.12,tilt_shape=0.6,grain=0.7,grain_scale=0.9,lightness_jitter=0.04)),
 (27,'SketchLiner','sketchLiner','Sketch liner','Sketching',dict(radius=2,hardness=0.85,flow=0.6,opacity=0.85,spacing=0.1,size_min=0.5,flow_min=0.4,smoothing=0.05,grain=0.15)),
 (28,'DipPen','dipPen','Dip pen','Inking',dict(radius=5,hardness=1,flow=1,spacing=0.05,size_min=0.05,size_gamma=2,smoothing=0.35,roundness=0.6,follow_direction=0.3,speed_size=0.35)),
 (29,'Ballpoint','ballpoint','Ballpoint pen','Inking',dict(radius=1.6,hardness=0.95,flow=0.8,spacing=0.08,size_min=0.9,flow_min=0.4,flow_gamma=1.2,smoothing=0.25,grain=0.1)),
 (30,'FeltTip','feltTip','Felt tip','Inking',dict(radius=4,hardness=0.9,flow=0.9,opacity=0.9,spacing=0.06,size_min=0.85,smoothing=0.3,roundness=0.9)),
 (31,'Wash','wash','Wash','Painting',dict(radius=40,hardness=0.2,flow=0.1,opacity=0.6,spacing=0.05,size_min=0.6,flow_min=0.5,smoothing=0.35,grain=0.35,grain_scale=4,size_jitter=0.05,lightness_jitter=0.05,speed_flow=0.3)),
 (32,'DryBrush','dryBrush','Dry brush','Painting',dict(radius=18,hardness=0.7,flow=0.8,spacing=0.08,size_min=0.5,flow_min=0.3,smoothing=0.15,roundness=0.4,follow_direction=1,angle=1.571,grain=1,grain_scale=0.8)),
 (33,'Acrylic','acrylic','Acrylic','Painting',dict(radius=20,hardness=0.8,flow=1,spacing=0.06,size_min=0.45,flow_min=0.7,smoothing=0.2,roundness=0.7,follow_direction=0.5,grain=0.15,grain_scale=2)),
 (34,'PaletteKnife','paletteKnife','Palette knife','Painting',dict(radius=22,hardness=0.95,flow=1,spacing=0.02,size_min=0.7,flow_min=0.8,smoothing=0.5,roundness=0.2,follow_direction=1,angle=1.571,grain=0.2,grain_scale=3)),
 (35,'FineAirbrush','fineAirbrush','Fine airbrush','Airbrush',dict(radius=8,hardness=0.2,flow=0.1,spacing=0.06,size_min=0.6,flow_min=0,flow_gamma=1.4,smoothing=0.3)),
 (36,'Conte','conte','Conté crayon','Texture',dict(radius=8,hardness=0.75,flow=0.8,spacing=0.08,size_min=0.5,flow_min=0.3,smoothing=0.1,roundness=0.35,tilt_shape=0.6,grain=0.85,grain_scale=1.8)),
 (37,'Sponge','sponge','Sponge','Texture',dict(radius=6,hardness=0.5,flow=0.5,spacing=1,size_min=0.8,flow_min=0.3,smoothing=0.1,scatter=3,count=6,size_jitter=0.6,flow_jitter=0.5,grain=0.6,grain_scale=2)),
 (38,'Leaves','leaves','Leaves','Texture',dict(radius=9,hardness=0.9,flow=0.95,spacing=1.4,size_min=0.6,smoothing=0.1,roundness=0.4,scatter=2.5,count=2,size_jitter=0.5,angle_jitter=0.5,lightness_jitter=0.35,hue_jitter=0.06,saturation_jitter=0.2)),
 (39,'Sparkle','sparkle','Sparkle','Texture',dict(radius=2.5,hardness=0.3,flow=1,spacing=3,size_min=0.8,smoothing=0.1,scatter=8,count=2,size_jitter=0.9,flow_jitter=0.6,lightness_jitter=0.2,hue_jitter=0.15)),
]
def v(p): d=dict(base); d.update(p[5]); return d
def f(x):
    s=repr(float(x))
    return s
def rust():
    variants="\n".join(f"    {p[1]} = {p[0]}," for p in P)
    arms=[]
    for p in P:
        d=v(p)
        arms.append(f"""            BrushPreset::{p[1]} => Brush {{
                name: "{p[3]}".into(),
                radius: {f(d['radius'])},
                hardness: {f(d['hardness'])},
                flow: {f(d['flow'])},
                opacity: {f(d['opacity'])},
                spacing: {f(d['spacing'])},
                size_pressure: PressureCurve::new({f(d['size_min'])}, {f(d['size_gamma'])}),
                flow_pressure: PressureCurve::new({f(d['flow_min'])}, {f(d['flow_gamma'])}),
                smoothing: {f(d['smoothing'])},
                angle: {f(d['angle'])},
                roundness: {f(d['roundness'])},
                tilt_shape: {f(d['tilt_shape'])},
                grain: {f(d['grain'])},
                grain_scale: {f(d['grain_scale'])},
                scatter: {f(d['scatter'])},
                count: {int(d['count'])},
                size_jitter: {f(d['size_jitter'])},
                flow_jitter: {f(d['flow_jitter'])},
                angle_jitter: {f(d['angle_jitter'])},
                follow_direction: {f(d['follow_direction'])},
                lightness_jitter: {f(d['lightness_jitter'])},
                hue_jitter: {f(d['hue_jitter'])},
                saturation_jitter: {f(d['saturation_jitter'])},
                speed_size: {f(d['speed_size'])},
                speed_flow: {f(d['speed_flow'])},
            }},""")
    alls=", ".join(f"BrushPreset::{p[1]}" for p in P)
    cats="\n".join(f"            BrushPreset::{p[1]} => BrushCategory::{p[4]}," for p in P)
    return variants, "\n".join(arms), alls, cats
def dart():
    enum=",\n".join(f"  {p[2]}({p[0]}, '{p[3]}', BrushCategory.{p[4].lower()})" for p in P)+";"
    arms=[]
    keys=[('radius','radius'),('hardness','hardness'),('flow','flow'),('opacity','opacity'),('spacing','spacing'),('sizeMin','size_min'),('sizeGamma','size_gamma'),('flowMin','flow_min'),('flowGamma','flow_gamma'),('smoothing','smoothing'),('angle','angle'),('roundness','roundness'),('tiltShape','tilt_shape'),('grain','grain'),('grainScale','grain_scale'),('scatter','scatter'),('count','count'),('sizeJitter','size_jitter'),('flowJitter','flow_jitter'),('angleJitter','angle_jitter'),('followDirection','follow_direction'),('lightnessJitter','lightness_jitter'),('hueJitter','hue_jitter'),('saturationJitter','saturation_jitter'),('speedSize','speed_size'),('speedFlow','speed_flow')]
    for p in P:
        d=v(p)
        body="\n".join(f"      {k}: {int(d[r]) if k=='count' else f(d[r])}," for k,r in keys)
        arms.append(f"    BrushPreset.{p[2]} => const BrushSettings(\n{body}\n    ),")
    return enum, "\n".join(arms)
def patch(path, start, end, body):
    text = open(path).read()
    a = text.index(start) + len(start)
    b = text.index(end, a)
    open(path, 'w').write(text[:a] + body + text[b:])

if __name__ == '__main__':
    # Run from the repository root; then cargo fmt and dart format.
    variants, arms, alls, cats = rust()
    rs = 'crates/mpaint-core/src/brush.rs'
    patch(rs, 'pub enum BrushPreset {\n', '\n}', variants)
    patch(rs, '    pub const ALL: [BrushPreset; ', ';', f'{len(P)}] = [\n        {alls},\n    ]')
    patch(rs, '        match self {\n', '\n        }', cats)
    patch(rs, '        // Generated by tool/gen_presets.py with the Dart table.\n        match preset {\n', '\n        }\n    }', arms)
    enum, darms = dart()
    dt = 'flutter/mpaint/lib/src/brush.dart'
    patch(dt, 'enum BrushPreset {\n', '\n\n  const BrushPreset(', enum)
    patch(dt, '=> switch (preset) {\n', '\n  };', darms)
    print(len(P), 'presets written')
