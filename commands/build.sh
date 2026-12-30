#!/bin/sh
set -eu
mkdir -p target/commands
cd target/commands
if ! test -f asm.jar; then
  curl -fsSL --retry 3 https://repo.maven.apache.org/maven2/org/ow2/asm/asm/9.9/asm-9.9.jar -o asm.jar
fi
echo '03d99a74ad1ee5c71334ef67437f4ef4fe3488caa7c96d8645abc73c8e2017d4  asm.jar' | sha256sum -c -
javac --release 8 -cp asm.jar -d . ../../commands/*.java
jar xf asm.jar org
printf 'Premain-Class: hosted.Grants\n' > manifest
jar cfm ../grants.jar manifest hosted org -C ../../commands LICENSE-ASM
