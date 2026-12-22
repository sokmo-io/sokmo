# Runs as the site's user, who owns every path here. A default ACL on `releases` and `shared` closes
# each new file to {{web_server}}, also when the app makes it world-readable. It replaces the umask too.
set -eu
umask 027
home=$1 base=$2 public=$3
shift 3
closed=d:u::rwx,d:g::-,d:o::-,d:u:{{web_server_user}}:-
mkdir -p -- "$base/releases" "$base/shared"
setfacl -m u:{{web_server_user}}:x -- "$home" "$base"
setfacl -m "$closed,u:{{web_server_user}}:x" -- "$base/releases" "$base/shared"
for folder in "$@"; do
    mkdir -p -- "$base/shared/$folder"
    case $public/ in
        "$folder"/) setfacl -m "$closed,d:u:{{web_server_user}}:rx,u:{{web_server_user}}:rx" -- "$base/shared/$folder" ;;
        "$folder"/*) setfacl -m u:{{web_server_user}}:x -- "$base/shared/$folder" ;;
    esac
done
