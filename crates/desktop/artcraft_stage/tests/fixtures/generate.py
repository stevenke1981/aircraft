#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Build the synthetic SaveManager files used by the Stage compatibility tests."""

import argparse
import json
from math import pi
from pathlib import Path


def fixture_uuid(number):
    return f"db000000-0000-4000-8000-{number:012x}"


def xyz(x, y, z):
    return {"x": x, "y": y, "z": z}


def transform(position=(0, 0, 0), rotation=(0, 0, 0), scale=(1, 1, 1)):
    return {"position": xyz(*position), "rotation": xyz(*rotation), "scale": xyz(*scale)}


def scene_object(version, number, name, title, media_id, data, pose, **style):
    return {
        "version": version,
        **pose,
        "object_name": name,
        "object_uuid": fixture_uuid(number),
        "object_user_data_name": title,
        "media_file_token": media_id,
        **style,
        "user_data": {"media_id": media_id, "name": title, **style, **data},
    }


def primitive(number, name, title, shape, pose, color, visible=True):
    return scene_object(
        2, number, name, title, "Parim",
        {"shapeKey": shape, "shapeType": shape, "isShape": True, "media_file_type": "none"},
        pose, color=color, metalness=0.25, shininess=0.5, specular=0.125,
        locked=False, visible=visible,
    )


def camera(camera_id, label, focal_length, position, rotation, look_at):
    return {
        "id": camera_id,
        "label": label,
        "focalLength": focal_length,
        "position": xyz(*position),
        "rotation": xyz(*rotation),
        "lookAt": xyz(*look_at),
    }


def viewport_camera(position, rotation):
    x, y, z = rotation
    return {
        "position": xyz(*position),
        "rotation": {"_x": x, "_y": y, "_z": z, "_order": "XYZ"},
    }


def current_scene():
    box = primitive(
        1, "Cube", "Painted block", "Box",
        transform((3.25, -2.5, 1.25), (pi / 2, pi / 2, 0), (1.5, 2.25, 0.75)),
        "#3d8fbb",
    )
    sphere = primitive(
        2, "Sphere", "Orbit marker", "Sphere",
        transform((-1.75, 0.375, 1.5)), "#f1a454", visible=False,
    )
    figure = scene_object(
        2, 3, "Workshop Figure", "Workshop figure reference", "m_stagefixturefigure0001",
        {
            "media_file_type": "glb",
            "isCharacter": True,
            "skeletonVisible": True,
            "fixtureSurfaceData": {"labels": ["matte", "soft"], "revision": 3},
        },
        transform((0.25, 0.5, -0.75), (0.1, -0.2, 0.3)),
        color="#b29976", metalness=0.125, shininess=0.4, specular=0.2, locked=True, visible=True,
    )
    figure["rigData"] = {
        "metadata": {"version": 4.6, "type": "Object", "generator": "Object3D.toJSON"},
        "object": {
            "uuid": fixture_uuid(40),
            "type": "Bone",
            "name": "mixamorigHipsFixture",
            "layers": 1,
            "matrix": [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0.7, 0, 1],
            "up": [0, 1, 0],
        },
    }
    volume = scene_object(
        2, 4, "Fog Sample", "Procedural fog reference", "Future::Volume",
        {"voxelSize": 0.75, "channels": ["density", "temperature"]},
        transform((0.0, 1.75, -2.0)), locked=False, visible=True,
    )
    volume["fixtureExtension"] = {"bounds": {"min": [-1, 0, -1], "max": [1, 2, 1]}}

    return {
        "version": 2,
        "scene": [box, sphere, figure, volume],
        "positivePrompt": "A small workshop with a painted block",
        "cameraAspectRatio": "horizontal_16_9",
        "timeline": {
            "duration": 6,
            "fps": 24,
            "tracks": [{
                "objectUuid": sphere["object_uuid"],
                "keyframes": [{
                    "id": fixture_uuid(50),
                    "time": 1.5,
                    "transform": transform((-0.75, 1.125, 2.5), (0.0, 0.7, 0.0)),
                    "easing": {"p1x": 0.35, "p1y": 0.15, "p2x": 0.7, "p2y": 0.9},
                }],
            }],
            "clipLanes": [{
                "id": fixture_uuid(51),
                "objectUuid": figure["object_uuid"],
                "strip": {
                    "id": fixture_uuid(52),
                    "sourceMediaId": "m_stagefixturegesture0001",
                    "name": "Reach",
                    "startTime": 1.25,
                    "duration": 2.0,
                    "loop": False,
                    "autoDuration": False,
                },
            }],
        },
        "skybox": "m_2",
        "camera_data": viewport_camera((-4.0, 3.5, 6.75), (-0.2, -0.5, 0.0)),
        "cameras": [
            camera("main", "Workshop view", 21, (-4.0, 3.5, 6.75), (-0.2, -0.5, 0.0), (0, 0.75, 0)),
            camera("cam2", "Shot camera", 42, (1.75, 1.2, 3.0), (0, 0.3, 0), (0.5, 0.75, -1.0)),
        ],
        "selectedCameraId": "main",
        "fixtureExtension": {"notes": ["warm light", "matte paint"]},
    }


def legacy_scene():
    figure = scene_object(
        1, 5, "Old Workshop Figure", "Legacy reference", "m_stagefixturelegacy0001",
        {}, transform((-2, 1.25, 0.25)),
        color="#af96a3", metalness=0.0, shininess=0.3, specular=0.2, locked=False,
    )
    del figure["user_data"]
    figure["media_file_type"] = "glb"
    box = scene_object(
        1, 6, "Box", "Legacy block", "Parim", {}, transform((-2.25, 0.4, -0.4)),
        color="#8b9d82", metalness=0.0, shininess=0.5, specular=0.2, locked=False,
    )
    del box["user_data"]
    return {
        "version": 1,
        "scene": [figure, box],
        "timeline": "",
        "skybox": "Default",
        "camera_data": viewport_camera((4, 3, 5), (0, 0, 0)),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="Verify committed fixtures match the generator.")
    args = parser.parse_args()
    root = Path(__file__).resolve().parent
    fixtures = {"save_manager_v2.json": current_scene(), "save_manager_legacy.json": legacy_scene()}
    stale = []
    for name, document in fixtures.items():
        expected = json.dumps(document, indent=2) + "\n"
        path = root / name
        if args.check:
            if not path.is_file() or path.read_text(encoding="utf-8") != expected:
                stale.append(name)
        else:
            path.write_text(expected, encoding="utf-8", newline="\n")

    if stale:
        parser.exit(1, "Regenerate fixture(s): " + ", ".join(stale) + "\n")


if __name__ == "__main__":
    main()
