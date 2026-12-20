# rencrc

Collectors use checksums to compare release files with recorded values and manage checksum tags in filenames.

## Language

**CRC32 tag**:
A filename element identifying an eight-digit hexadecimal CRC32 value.
_Avoid_: Any eight hexadecimal characters

**Calculated CRC32**:
The CRC32 of the file's current bytes.
_Avoid_: Actual tag

**Expected CRC32**:
A reference value from a **CRC32 tag**, an **SFV manifest**, or a value supplied directly.
_Avoid_: Correct CRC

**SFV manifest**:
A list pairing filenames with their **expected CRC32** values.

**Calculation**:
Determination of a file's **calculated CRC32**.

**Extraction**:
Reading a **CRC32 tag** from a filename without reading file contents.

**Verification**:
Comparison of the **calculated CRC32** with an **expected CRC32**.
_Avoid_: Validation of authenticity

**Append**:
Addition of a **CRC32 tag** containing the **calculated CRC32** to an untagged filename.

**Removal**:
Deletion of a **CRC32 tag** from a filename without changing file contents.

**Replacement**:
Substitution of the **calculated CRC32** for the current **CRC32 tag** value.
_Avoid_: Repair

**Reformatting**:
A change to the presentation of a **CRC32 tag** that preserves its value.
_Avoid_: Replacement

**Tag candidate**:
A filename element that resembles a **CRC32 tag** but may instead identify a release group or other metadata.

**Source conflict**:
Different **expected CRC32** values for the same file from sources being checked together.
_Avoid_: File corruption

**Destination conflict**:
A proposed filename that would overwrite another file or compete with another proposed rename.

**Companion file**:
A separate file associated with a video by name, such as a subtitle. Its **calculated CRC32** describes its own contents, not the video.
_Avoid_: Copy of the video

**Skipped file**:
A selected file for which the requested operation was not performed, for example an already tagged file during **append**. A skip is not a successful **verification**.
