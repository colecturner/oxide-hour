"""Builds the Tectonyx's Stomp and Roar actions on TectonyxRig in
assets/kaiju/tectonyx.blend (outside version control), keyed like its
Emerge: world-axis pitches on the idle pose, the pelvis moved by an offset
from its idle height, the feet kept level. Then, with --save, saves the
blend and exports tectonyx.glb beside it for `oxide-hour-tools glb-to-w3d`
(IDTectonyx_STOM.w3d and IDTectonyx_ROAR.w3d). Headless:
blender -b assets/kaiju/tectonyx.blend --python tools/kaiju_actions.py -- --save"""
import bpy, json, sys, math
from mathutils import Quaternion, Vector

SAVE = '--save' in sys.argv
rig = bpy.data.objects['TectonyxRig']; arm = rig.data; sc = bpy.context.scene
ad = rig.animation_data
ad.action = bpy.data.actions['Idle']; sc.frame_set(1)
idle = {pb.name: (pb.location.copy(), pb.rotation_quaternion.copy()) for pb in rig.pose.bones}
bpy.context.view_layer.update()
pelvis0 = rig.pose.bones['pelvis'].head.copy()
toes0 = rig.pose.bones['toes.L'].tail.z


def pitch(a): return Quaternion((0, 1, 0), math.radians(-a))   # +a: nose up / limb forward
def roll(a): return Quaternion((1, 0, 0), math.radians(a))
def yaw(a): return Quaternion((0, 0, 1), math.radians(a))


def local(bname, qw):
    R = arm.bones[bname].matrix_local.to_quaternion()
    return R.inverted() @ qw @ R


Z = dict(tilt=0, dz=0.0, dx=0.0, neck=0, head=0, jaw=0, chest=0, spine=0,
         aL=(0, 0, 0), aR=(0, 0, 0), lL=(0, 0, 0), lR=(0, 0, 0), tail=0, rl=0, hy=0)


def K(f, **kw):
    d = dict(Z); d.update(kw); d['f'] = f; return d


# Tectonic Stomp, 40 frames: crouch, rear up onto the tail with both legs
# drawn up, then land on both feet at frame 15 (the quake's lifetime is
# 500 ms) with the arms thrown down and the jaw open, settle, recover.
STOMP = [
    K(0),
    K(5,  tilt=-6, dz=-2.2, neck=-4, head=-4, chest=-2, aL=(10, 15, 5), aR=(10, 15, 5),
          lL=(28, -40, 0), lR=(28, -40, 0), tail=6),
    K(10, tilt=26, dz=5.5, dx=-1.0, neck=14, head=12, jaw=18, chest=8, spine=4,
          aL=(-70, 40, 20), aR=(-70, 40, 20), lL=(42, -62, 0), lR=(36, -55, 0), tail=-14),
    K(12, tilt=28, dz=6.0, dx=-0.8, neck=16, head=14, jaw=24, chest=9, spine=5,
          aL=(-80, 45, 25), aR=(-80, 45, 25), lL=(45, -60, 0), lR=(40, -58, 0), tail=-16),
    K(15, tilt=-10, dz=-2.4, dx=0.6, neck=-10, head=-12, jaw=34, chest=-4, spine=-3,
          aL=(55, 10, -10), aR=(55, 10, -10), lL=(34, -50, 0), lR=(34, -50, 0), tail=14, rl=0),
    K(18, tilt=-8, dz=-2.1, dx=0.6, neck=-8, head=-10, jaw=30, chest=-3, spine=-2,
          aL=(48, 12, -8), aR=(48, 12, -8), lL=(30, -46, 0), lR=(30, -46, 0), tail=10, rl=2),
    K(22, tilt=-5, dz=-1.6, dx=0.4, neck=-2, head=-4, jaw=16, chest=-1,
          aL=(30, 14, -4), aR=(30, 14, -4), lL=(20, -32, 0), lR=(20, -32, 0), tail=6, rl=-1.5),
    K(30, tilt=-2, dz=-0.5, neck=2, head=2, jaw=6, aL=(10, 6, 0), aR=(10, 6, 0),
          lL=(8, -12, 0), lR=(8, -12, 0), tail=2),
    K(39),
]

# Roar, 60 frames (two seconds): a breath in with the head low, then the
# head and neck thrown up, the jaw wide and the chest pushed out, arms
# spread, held with a shake, and back down.
ROAR = [
    K(0),
    K(8,  tilt=-4, dz=-0.8, neck=-8, head=-10, jaw=4, chest=-5, spine=-2,
          aL=(12, 20, 5), aR=(12, 20, 5), tail=4),
    K(16, tilt=7, dz=-0.45, neck=26, head=22, jaw=46, chest=12, spine=6,
          aL=(-25, -10, -20), aR=(-25, -10, -20), lL=(4, -6, 0), lR=(4, -6, 0), tail=-8),
    K(22, tilt=8, dz=-0.45, neck=28, head=24, jaw=50, chest=13, spine=6, hy=4,
          aL=(-28, -12, -22), aR=(-28, -12, -22), lL=(4, -6, 0), lR=(4, -6, 0), tail=-9, rl=1.5),
    K(28, tilt=8, dz=-0.45, neck=27, head=22, jaw=48, chest=13, spine=6, hy=-4,
          aL=(-26, -12, -22), aR=(-26, -12, -22), lL=(4, -6, 0), lR=(4, -6, 0), tail=-8, rl=-1.5),
    K(34, tilt=8, dz=-0.45, neck=28, head=25, jaw=50, chest=13, spine=6, hy=4,
          aL=(-28, -12, -22), aR=(-28, -12, -22), lL=(4, -6, 0), lR=(4, -6, 0), tail=-9, rl=1.5),
    K(40, tilt=8, dz=-0.45, neck=27, head=22, jaw=47, chest=12, spine=6, hy=-3,
          aL=(-26, -12, -22), aR=(-26, -12, -22), lL=(4, -6, 0), lR=(4, -6, 0), tail=-8, rl=-1),
    K(46, tilt=6, dz=-0.3, neck=22, head=18, jaw=40, chest=10, spine=5,
          aL=(-20, -8, -15), aR=(-20, -8, -15), lL=(3, -4, 0), lR=(3, -4, 0), tail=-6),
    K(53, tilt=1, neck=4, head=2, jaw=8, chest=2, spine=1, aL=(-3, 0, -3), aR=(-3, 0, -3), tail=-1),
    K(59),
]


def build(name, keys):
    old = bpy.data.actions.get(name)
    if old: bpy.data.actions.remove(old)
    act = bpy.data.actions.new(name); act.use_fake_user = True
    ad.action = act
    if ad.action_slot is None and hasattr(act.slots, 'new'):
        ad.action_slot = act.slots.new('OBJECT', rig.name)
    prevq = {}
    report = []

    def setq(pb, q):
        if pb.name in prevq: q.make_compatible(prevq[pb.name])
        prevq[pb.name] = q.copy(); pb.rotation_quaternion = q

    for k in keys:
        fr = k['f'] + 1; sc.frame_set(fr)
        for pb in rig.pose.bones:
            pb.location = idle[pb.name][0].copy(); pb.rotation_quaternion = idle[pb.name][1].copy()
        P = rig.pose.bones
        def d(b, qw): return local(b, qw) @ idle[b][1]
        setq(P['root'], d('root', roll(k['rl']) @ pitch(k['tilt'])))
        for b, a in (('spine1', k['spine']), ('chest', k['chest']), ('neck', k['neck'])):
            setq(P[b], d(b, pitch(a)))
        setq(P['head'], d('head', yaw(k['hy']) @ pitch(k['head'])))
        setq(P['jaw'], d('jaw', pitch(-k['jaw'])))
        for s in 'LR':
            up, fo, ha = k['a' + s]
            setq(P['upperarm.' + s], d('upperarm.' + s, pitch(up)))
            setq(P['forearm.' + s], d('forearm.' + s, pitch(fo)))
            setq(P['hand.' + s], d('hand.' + s, pitch(-ha)))
            th, sh, ft = k['l' + s]
            setq(P['thigh.' + s], d('thigh.' + s, pitch(th)))
            setq(P['shin.' + s], d('shin.' + s, pitch(sh)))
            footc = -(k['tilt'] + th + sh) * 0.75 + ft
            setq(P['foot.' + s], d('foot.' + s, pitch(footc)))
            setq(P['toes.' + s], d('toes.' + s, pitch(0)))
        for i in range(1, 6):
            setq(P['tail%d' % i], d('tail%d' % i, pitch(k['tail'])))
        setq(P['MouthFX01'], idle['MouthFX01'][1].copy())
        bpy.context.view_layer.update()
        if k['dz'] or k['dx']:
            cur = P['pelvis'].head.copy()
            want = pelvis0 + Vector((k['dx'], 0, k['dz']))
            R = arm.bones['root'].matrix_local.to_3x3()
            P['root'].location = idle['root'][0] + R.inverted() @ (want - cur)
            bpy.context.view_layer.update()
        for pb in rig.pose.bones:
            pb.keyframe_insert('location', frame=fr, group=pb.name)
            pb.keyframe_insert('rotation_quaternion', frame=fr, group=pb.name)
        report.append((k['f'], {
            'toeL': round(P['toes.L'].tail.z - toes0, 2), 'toeR': round(P['toes.R'].tail.z - toes0, 2),
            'heelL': round(P['foot.L'].head.z - toes0, 2), 'head': round(P['head'].tail.z, 1),
            'pelvis': round(P['pelvis'].head.z, 1)}))
    return act, report


out = {}
for name, keys in (('Stomp', STOMP), ('Roar', ROAR)):
    act, rep = build(name, keys)
    out[name] = {'range': tuple(act.frame_range), 'keys': rep}
print("JSON" + json.dumps(out))
if SAVE:
    ad.action = bpy.data.actions['Idle']; sc.frame_set(1)
    bpy.ops.wm.save_mainfile()
    for o in bpy.context.view_layer.objects: o.select_set(False)
    for n in ('TectonyxRig', 'Tectonyx', 'HOUSECOLOR'):
        bpy.data.objects[n].select_set(True)
    bpy.context.view_layer.objects.active = rig
    bpy.ops.export_scene.gltf(filepath=bpy.path.abspath('//tectonyx.glb'), export_format='GLB',
                              use_selection=True, export_animation_mode='ACTIONS', export_skins=True)
