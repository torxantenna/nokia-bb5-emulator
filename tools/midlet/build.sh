#!/bin/sh
# Build check.jar and check.jad, a small test program for the phone, into target/midlet.
# Needs a JDK (tried with 21) and curl. ProGuard, which adds the type tables that the phone's Java
# wants, is downloaded once; it is a build tool only, and nothing of it ends up in the result.
set -eu
cd "$(dirname "$0")"
out=../../target/midlet
version=6.2.2
sha256=7587a3a415d6aea1946f597f4babe710a245f085bac4dc5e7cda653acfc39b03
proguard=$out/proguard-$version.jar
mkdir -p "$out"

good() { [ -f "$proguard" ] && echo "$sha256  $proguard" | sha256sum -c --quiet 2>/dev/null; }
tries=0
until good; do
    tries=$((tries + 1))
    [ $tries -le 8 ] || { echo "could not download ProGuard $version" >&2; exit 1; }
    [ $tries -eq 1 ] || sleep 3
    curl -sSf -m 60 -o "$proguard" \
        "https://repo1.maven.org/maven2/net/sf/proguard/proguard-base/$version/proguard-base-$version.jar" || true
done

rm -rf "$out/stubs" "$out/classes"
mkdir -p "$out/stubs" "$out/classes"
# The stubs stand for the phone's own classes, java.lang included, so that only what they list can be used.
javac -nowarn -source 8 -target 8 -bootclasspath "$out/stubs" -d "$out/stubs" $(find stubs -name '*.java')
javac -nowarn -source 8 -target 8 -bootclasspath "$out/stubs" -d "$out/classes" src/*.java

cat > "$out/manifest" <<'M'
MIDlet-Name: Emulator Check
MIDlet-Version: 1.0
MIDlet-Vendor: nokia-bb5-emulator
MIDlet-1: Emulator Check,,Check
MicroEdition-Configuration: CLDC-1.1
MicroEdition-Profile: MIDP-2.0
M
jar cfm "$out/plain.jar" "$out/manifest" -C "$out/classes" .
rm -f "$out/check.jar"
java -jar "$proguard" -injars "$out/plain.jar" -outjars "$out/check.jar" -libraryjars "$out/stubs" \
    -target 1.3 -microedition -dontobfuscate -dontoptimize -dontnote \
    -keep 'public class Check' > "$out/proguard.log" || { cat "$out/proguard.log" >&2; exit 1; }
{
    grep -v '^MicroEdition' "$out/manifest"
    echo "MIDlet-Jar-URL: check.jar"
    echo "MIDlet-Jar-Size: $(wc -c < "$out/check.jar" | tr -d ' ')"
} > "$out/check.jad"
echo "built $(cd "$out" && pwd)/check.jar"
