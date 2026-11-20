# Iron Dunes: renders the secret unit's cameo sources. Original work, 2026.
# GPL v3 or later with additional terms. See LICENSE.md.
#
# Renders Tectonyx's cameos from assets/kaiju/tectonyx.blend (run headless:
# blender -b tectonyx.blend --python tools/kaiju_render_cameos.py -- OUTDIR;
# then tools/kaiju_cameos.py OUTDIR crates/logic/assets/kaiju/IDTectCameos.tga
# packs them). The .blend is not committed (assets/kaiju is ignored). Zero Hour's
# unit portraits are a three-quarter view of the unit against a warm desert
# dusk; the ability buttons are close crops of a pose for each ability.
import bpy
import math
import sys
from mathutils import Vector

out = sys.argv[sys.argv.index("--") + 1]
scene = bpy.context.scene
scene.render.engine = "BLENDER_EEVEE" if "BLENDER_EEVEE" in [e.identifier for e in bpy.types.RenderSettings.bl_rna.properties["engine"].enum_items] else scene.render.engine
scene.render.resolution_x = 480
scene.render.resolution_y = 384
scene.render.resolution_percentage = 100
scene.render.film_transparent = False
scene.render.image_settings.file_format = "PNG"
scene.view_settings.view_transform = "Standard"

# Sky: a dusk gradient from warm horizon to violet top.
world = bpy.data.worlds.new("Dusk")
scene.world = world
world.use_nodes = True
nt = world.node_tree
nt.nodes.clear()
tex = nt.nodes.new("ShaderNodeTexCoord")
sep = nt.nodes.new("ShaderNodeSeparateXYZ")
ramp = nt.nodes.new("ShaderNodeValToRGB")
bg = nt.nodes.new("ShaderNodeBackground")
outn = nt.nodes.new("ShaderNodeOutputWorld")
nt.links.new(tex.outputs["Window"], sep.inputs[0])
nt.links.new(sep.outputs["Y"], ramp.inputs[0])
ramp.color_ramp.elements[0].position = 0.0
ramp.color_ramp.elements[0].color = (1.0, 0.62, 0.25, 1)
ramp.color_ramp.elements[1].position = 1.0
ramp.color_ramp.elements[1].color = (0.32, 0.22, 0.42, 1)
mid = ramp.color_ramp.elements.new(0.45)
mid.color = (0.95, 0.55, 0.38, 1)
nt.links.new(ramp.outputs["Color"], bg.inputs["Color"])
bg.inputs["Strength"].default_value = 1.0
nt.links.new(bg.outputs[0], outn.inputs[0])

# Ground: sand.
bpy.ops.mesh.primitive_plane_add(size=600, location=(0, 0, 0))
ground = bpy.context.active_object
mat = bpy.data.materials.new("Sand")
mat.use_nodes = True
bsdf = mat.node_tree.nodes.get("Principled BSDF")
bsdf.inputs["Base Color"].default_value = (0.55, 0.40, 0.24, 1)
bsdf.inputs["Roughness"].default_value = 1.0
ground.data.materials.append(mat)

# House colour: a dark red, as a player colour would tint it.
for m in bpy.data.materials:
    if m.name == "HOUSECOLOR" and m.use_nodes:
        b = m.node_tree.nodes.get("Principled BSDF")
        if b:
            b.inputs["Base Color"].default_value = (0.45, 0.05, 0.04, 1)

# Lights: a low warm sun from the front left, a cool fill.
for o in list(bpy.data.objects):
    if o.type == "LIGHT":
        bpy.data.objects.remove(o)
sun = bpy.data.lights.new("Sun", "SUN")
sun.energy = 4.0
sun.color = (1.0, 0.85, 0.65)
so = bpy.data.objects.new("Sun", sun)
scene.collection.objects.link(so)
so.rotation_euler = (math.radians(55), 0, math.radians(120))
fill = bpy.data.lights.new("Fill", "SUN")
fill.energy = 1.2
fill.color = (0.6, 0.65, 1.0)
fo = bpy.data.objects.new("Fill", fill)
scene.collection.objects.link(fo)
fo.rotation_euler = (math.radians(60), 0, math.radians(-60))

rig = bpy.data.objects["TectonyxRig"]
cam = scene.camera


def look(loc, target, lens):
    cam.location = Vector(loc)
    d = Vector(target) - cam.location
    cam.rotation_euler = d.to_track_quat("-Z", "Y").to_euler()
    cam.data.lens = lens


def pose(action, frame):
    if rig.animation_data is None:
        rig.animation_data_create()
    rig.animation_data.action = bpy.data.actions[action]
    scene.frame_set(frame)


shots = [
    ("portrait", "Idle", 1, (34, -26, 13), (4, 0, 10), 45),
    ("breath", "Attack_Breath", 70, (24, -12, 16), (12, 0, 14), 55),
    ("stomp", "Attack_Stomp", 22, (22, -24, 3), (0, 0, 5), 32),
    ("roar", "Attack_Breath", 30, (22, -6, 15), (11, 0, 14.5), 70),
    ("burrow", "Emerge", 40, (30, -30, 22), (0, 0, 4), 40),
]
for name, action, frame, loc, target, lens in shots:
    pose(action, frame)
    look(loc, target, lens)
    scene.render.filepath = f"{out}/{name}.png"
    bpy.ops.render.render(write_still=True)
