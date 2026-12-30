#!/bin/sh
set -eu
sh commands/build.sh
curl -fsSL --retry 3 https://libraries.minecraft.net/com/mojang/brigadier/1.3.10/brigadier-1.3.10.jar -o target/brigadier.jar
echo 'c8ee4136e474ac7723ca2b432ec8d1a2bc88ef7d1ec57c314ba9e33cdc83dd75  target/brigadier.jar' | sha256sum -c -
javac --release 8 -cp target/brigadier.jar -d target tests/Commands.java
java -javaagent:target/grants.jar=tp,teleport -cp target/brigadier.jar:target Commands
