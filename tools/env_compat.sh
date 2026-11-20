# Sourced by the tools. The project was Iron Dunes up to 1.0.0 and its
# settings were IRON_DUNES_*; they are now OXIDE_HOUR_*. Each setting still
# exported under its old name is copied to the new name when that is unset,
# so older shells and env files keep working, and the old name is then
# unset, so a later `env -u OXIDE_HOUR_X` really clears the setting (the
# programs also read an old name when the new one is unset).
for _old in $(compgen -e | grep '^IRON_DUNES_'); do
  _new=OXIDE_HOUR_${_old#IRON_DUNES_}
  [ -n "${!_new+x}" ] || export "$_new=${!_old}"
  unset "$_old"
done
unset _old _new
