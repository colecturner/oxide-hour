// Based on EA's OverlordContain.cpp, TransportContain.cpp, OpenContain.cpp,
// TunnelContain.cpp, Object.cpp and Thing.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Payloads containers make for themselves: `OverlordContain::createPayload`,
//! `TransportContain::createPayload` and `HelixContain`'s
//! (OverlordContain.cpp, TransportContain.cpp, HelixContain.cpp).

use super::*;

/// Which of the containers built on `TransportContain` a module is.
#[derive(Clone, Copy)]
pub(crate) enum Kind<'a> {
    Transport,
    Overlord(&'a OverlordContainModuleData),
    /// A combat bike.
    RiderChange(&'a RiderChangeContainModuleData),
    InternetHack,
    Helix,
}

/// `OverlordContain::createPayload`, from `onObjectCreated`: each payload
/// template that exists is made on the container's team and put inside
/// if the container can take it, with its load sounds off. A payload the
/// container cannot take stays where it was made.
pub(crate) fn create_payload(
    list: &mut ObjectList,
    container: usize,
    module: usize,
    data: &OverlordContainModuleData,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    overlord(list, container, module).load_sounds_enabled = false;
    for name in &data.payload_template_names {
        let Some(template) = ctx.things.find_index(name) else {
            continue;
        };
        let team = list.objects[container].team;
        let payload = new_object(list, ctx, template, Some(team), 0)?;
        let kind = Kind::Overlord(data);
        if is_valid_container_for(
            list,
            container,
            module,
            payload,
            &data.transport,
            kind,
            ctx,
            true,
        ) {
            add_to_contain(list, container, module, payload, &data.transport, kind, ctx)?;
        }
    }
    let contain = overlord(list, container, module);
    contain.load_sounds_enabled = true;
    contain.payload_created = true;
    Ok(())
}

/// `TransportContain::createPayload`: the payload's template is made
/// that many times on the controlling player's default team, each put
/// inside if the transport can take it, with the load sounds off.
pub(super) fn create_transport_payload(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    data: &TransportContainModuleData,
    kind: Kind<'_>,
) -> io::Result<()> {
    let payload = &data.initial_payload;
    let Some(template) = ctx.things.find_index(&payload.template_name) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "a transport's initial payload names no template",
        ));
    };
    let player = controlling_player(list, ctx, container);
    let Some(team) = ctx.players.players[player].default_team else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "a transport's player has no default team",
        ));
    };
    overlord(list, container, module).load_sounds_enabled = false;
    for _ in 0..payload.count {
        let rider = new_object(list, ctx, template, Some(team), 0)?;
        if is_valid_container_for(list, container, module, rider, data, kind, ctx, true) {
            add_to_contain(list, container, module, rider, data, kind, ctx)?;
        }
    }
    overlord(list, container, module).load_sounds_enabled = true;
    Ok(())
}

/// `HelixContain::onObjectCreated` (`createPayload`): each payload
/// template that exists is made on the container's team and put inside if
/// the Helix can take it, with the load sounds off; a portable structure
/// becomes the one it carries. A payload it cannot take stays where it was
/// made. The payload counts as made either way.
pub(crate) fn create_helix_payload(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    data: &HelixContainModuleData,
) -> io::Result<()> {
    overlord(list, container, module).load_sounds_enabled = false;
    for name in &data.payload_template_names {
        let Some(template) = ctx.things.find_index(name) else {
            continue;
        };
        let team = list.objects[container].team;
        let payload = new_object(list, ctx, template, Some(team), 0)?;
        if is_valid_container_for(
            list,
            container,
            module,
            payload,
            &data.transport,
            Kind::Helix,
            ctx,
            true,
        ) {
            add_to_contain(
                list,
                container,
                module,
                payload,
                &data.transport,
                Kind::Helix,
                ctx,
            )?;
        }
    }
    let contain = overlord(list, container, module);
    contain.load_sounds_enabled = true;
    contain.payload_created = true;
    Ok(())
}
