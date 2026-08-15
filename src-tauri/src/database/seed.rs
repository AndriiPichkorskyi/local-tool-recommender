// File overview: Seeds the reference capability catalog, curated applications, examples, and mappings.

use super::models::{
    ApplicationCapabilityRecord, ApplicationInstructionRecord, ApplicationRecord,
    CapabilityExampleRecord, CapabilityRecord,
};
use super::{DatabaseResult, Repository};

#[derive(Debug, PartialEq)]
pub struct SeedSummary {
    pub application_capabilities_count: i64,
    pub application_instructions_count: i64,
    pub application_metadata_count: i64,
    pub applications_count: i64,
    pub capabilities_count: i64,
    pub capability_evidence_count: i64,
    pub capability_examples_count: i64,
    pub detected_applications_count: i64,
    pub documentation_sources_count: i64,
    pub english_examples_count: i64,
    pub ukrainian_examples_count: i64,
}

struct CapabilitySeed {
    id: &'static str,
    name: &'static str,
    description: &'static str,
}

struct ApplicationSeed {
    id: &'static str,
    identifier: Option<&'static str>,
    name: &'static str,
    platform: &'static str,
    is_system: bool,
    is_free: bool,
    is_local: bool,
}

struct MappingSeed {
    application_id: &'static str,
    capability_id: &'static str,
    confidence: f64,
}

struct ExampleSeed {
    id: &'static str,
    capability_id: &'static str,
    text: &'static str,
    language: &'static str,
}

struct InstructionSeed {
    id: &'static str,
    application_id: &'static str,
    capability_id: &'static str,
    language: &'static str,
    content: &'static str,
}

const CAPABILITIES: &[CapabilitySeed] = &[
    CapabilitySeed {
        id: "screen.capture",
        name: "Take a screenshot",
        description: "Capture the screen or a selected area as an image.",
    },
    CapabilitySeed {
        id: "screen.record",
        name: "Record the screen",
        description: "Create a video recording of the screen or a selected area.",
    },
    CapabilitySeed {
        id: "image.ocr",
        name: "Extract text from an image",
        description: "Recognize readable text from an image file.",
    },
    CapabilitySeed {
        id: "image.resize",
        name: "Resize an image",
        description: "Change image dimensions while keeping the work local.",
    },
    CapabilitySeed {
        id: "image.convert",
        name: "Convert an image",
        description: "Convert an image between common file formats.",
    },
    CapabilitySeed {
        id: "video.compress",
        name: "Compress a video",
        description: "Reduce video file size with a local tool.",
    },
    CapabilitySeed {
        id: "video.convert",
        name: "Convert a video",
        description: "Convert video files between common formats.",
    },
    CapabilitySeed {
        id: "pdf.merge",
        name: "Merge PDFs",
        description: "Combine multiple PDF files or pages into one document.",
    },
    CapabilitySeed {
        id: "pdf.split",
        name: "Split a PDF",
        description: "Extract pages or split a PDF into smaller documents.",
    },
    CapabilitySeed {
        id: "files.batch_rename",
        name: "Batch rename files",
        description: "Rename multiple files with a repeatable naming pattern.",
    },
    CapabilitySeed {
        id: "files.archive",
        name: "Create or extract archives",
        description: "Create compressed archives or extract archived files.",
    },
    CapabilitySeed {
        id: "system.info",
        name: "View system information",
        description: "Inspect local operating system and hardware information.",
    },
];

const APPLICATIONS: &[ApplicationSeed] = &[
    ApplicationSeed {
        id: "macos-screenshot",
        identifier: Some("com.apple.screenshot.launcher"),
        name: "Screenshot",
        platform: "macos",
        is_system: true,
        is_free: true,
        is_local: true,
    },
    ApplicationSeed {
        id: "macos-preview",
        identifier: Some("com.apple.Preview"),
        name: "Preview",
        platform: "macos",
        is_system: true,
        is_free: true,
        is_local: true,
    },
    ApplicationSeed {
        id: "macos-finder",
        identifier: Some("com.apple.finder"),
        name: "Finder",
        platform: "macos",
        is_system: true,
        is_free: true,
        is_local: true,
    },
    ApplicationSeed {
        id: "macos-archive-utility",
        identifier: Some("com.apple.archiveutility"),
        name: "Archive Utility",
        platform: "macos",
        is_system: true,
        is_free: true,
        is_local: true,
    },
    ApplicationSeed {
        id: "macos-system-information",
        identifier: Some("com.apple.SystemProfiler"),
        name: "System Information",
        platform: "macos",
        is_system: true,
        is_free: true,
        is_local: true,
    },
    ApplicationSeed {
        id: "macos-quicktime-player",
        identifier: Some("com.apple.QuickTimePlayerX"),
        name: "QuickTime Player",
        platform: "macos",
        is_system: true,
        is_free: true,
        is_local: true,
    },
    ApplicationSeed {
        id: "windows-snipping-tool",
        identifier: None,
        name: "Snipping Tool",
        platform: "windows",
        is_system: true,
        is_free: true,
        is_local: true,
    },
    ApplicationSeed {
        id: "windows-paint",
        identifier: None,
        name: "Paint",
        platform: "windows",
        is_system: true,
        is_free: true,
        is_local: true,
    },
    ApplicationSeed {
        id: "windows-file-explorer",
        identifier: None,
        name: "File Explorer",
        platform: "windows",
        is_system: true,
        is_free: true,
        is_local: true,
    },
    ApplicationSeed {
        id: "windows-system-information",
        identifier: None,
        name: "System Information",
        platform: "windows",
        is_system: true,
        is_free: true,
        is_local: true,
    },
    ApplicationSeed {
        id: "linux-gnome-screenshot",
        identifier: None,
        name: "Screenshot",
        platform: "linux",
        is_system: true,
        is_free: true,
        is_local: true,
    },
    ApplicationSeed {
        id: "linux-files",
        identifier: None,
        name: "Files",
        platform: "linux",
        is_system: true,
        is_free: true,
        is_local: true,
    },
    ApplicationSeed {
        id: "linux-archive-manager",
        identifier: None,
        name: "Archive Manager",
        platform: "linux",
        is_system: true,
        is_free: true,
        is_local: true,
    },
    ApplicationSeed {
        id: "linux-settings-about",
        identifier: None,
        name: "Settings / About",
        platform: "linux",
        is_system: true,
        is_free: true,
        is_local: true,
    },
    ApplicationSeed {
        id: "handbrake",
        identifier: None,
        name: "HandBrake",
        platform: "cross-platform",
        is_system: false,
        is_free: true,
        is_local: true,
    },
    ApplicationSeed {
        id: "ffmpeg",
        identifier: None,
        name: "FFmpeg",
        platform: "cross-platform",
        is_system: false,
        is_free: true,
        is_local: true,
    },
    ApplicationSeed {
        id: "tesseract",
        identifier: None,
        name: "Tesseract",
        platform: "cross-platform",
        is_system: false,
        is_free: true,
        is_local: true,
    },
    ApplicationSeed {
        id: "imagemagick",
        identifier: None,
        name: "ImageMagick",
        platform: "cross-platform",
        is_system: false,
        is_free: true,
        is_local: true,
    },
    ApplicationSeed {
        id: "pdf-arranger",
        identifier: None,
        name: "PDF Arranger",
        platform: "cross-platform",
        is_system: false,
        is_free: true,
        is_local: true,
    },
    ApplicationSeed {
        id: "obs-studio",
        identifier: None,
        name: "OBS Studio",
        platform: "cross-platform",
        is_system: false,
        is_free: true,
        is_local: true,
    },
];

const MAPPINGS: &[MappingSeed] = &[
    MappingSeed {
        application_id: "macos-screenshot",
        capability_id: "screen.capture",
        confidence: 0.95,
    },
    MappingSeed {
        application_id: "macos-screenshot",
        capability_id: "screen.record",
        confidence: 0.90,
    },
    MappingSeed {
        application_id: "macos-quicktime-player",
        capability_id: "screen.record",
        confidence: 0.88,
    },
    MappingSeed {
        application_id: "obs-studio",
        capability_id: "screen.record",
        confidence: 0.95,
    },
    MappingSeed {
        application_id: "windows-snipping-tool",
        capability_id: "screen.capture",
        confidence: 0.95,
    },
    MappingSeed {
        application_id: "linux-gnome-screenshot",
        capability_id: "screen.capture",
        confidence: 0.90,
    },
    MappingSeed {
        application_id: "macos-preview",
        capability_id: "image.ocr",
        confidence: 0.85,
    },
    MappingSeed {
        application_id: "macos-preview",
        capability_id: "image.resize",
        confidence: 0.75,
    },
    MappingSeed {
        application_id: "macos-preview",
        capability_id: "image.convert",
        confidence: 0.75,
    },
    MappingSeed {
        application_id: "windows-paint",
        capability_id: "image.resize",
        confidence: 0.70,
    },
    MappingSeed {
        application_id: "windows-paint",
        capability_id: "image.convert",
        confidence: 0.60,
    },
    MappingSeed {
        application_id: "imagemagick",
        capability_id: "image.resize",
        confidence: 0.95,
    },
    MappingSeed {
        application_id: "imagemagick",
        capability_id: "image.convert",
        confidence: 0.95,
    },
    MappingSeed {
        application_id: "tesseract",
        capability_id: "image.ocr",
        confidence: 0.95,
    },
    MappingSeed {
        application_id: "handbrake",
        capability_id: "video.compress",
        confidence: 0.95,
    },
    MappingSeed {
        application_id: "ffmpeg",
        capability_id: "video.compress",
        confidence: 0.92,
    },
    MappingSeed {
        application_id: "handbrake",
        capability_id: "video.convert",
        confidence: 0.85,
    },
    MappingSeed {
        application_id: "ffmpeg",
        capability_id: "video.convert",
        confidence: 0.95,
    },
    MappingSeed {
        application_id: "macos-preview",
        capability_id: "pdf.merge",
        confidence: 0.85,
    },
    MappingSeed {
        application_id: "macos-preview",
        capability_id: "pdf.split",
        confidence: 0.80,
    },
    MappingSeed {
        application_id: "pdf-arranger",
        capability_id: "pdf.merge",
        confidence: 0.95,
    },
    MappingSeed {
        application_id: "pdf-arranger",
        capability_id: "pdf.split",
        confidence: 0.95,
    },
    MappingSeed {
        application_id: "macos-finder",
        capability_id: "files.batch_rename",
        confidence: 0.85,
    },
    MappingSeed {
        application_id: "macos-finder",
        capability_id: "files.archive",
        confidence: 0.70,
    },
    MappingSeed {
        application_id: "macos-archive-utility",
        capability_id: "files.archive",
        confidence: 0.95,
    },
    MappingSeed {
        application_id: "windows-file-explorer",
        capability_id: "files.archive",
        confidence: 0.80,
    },
    MappingSeed {
        application_id: "linux-files",
        capability_id: "files.archive",
        confidence: 0.70,
    },
    MappingSeed {
        application_id: "linux-archive-manager",
        capability_id: "files.archive",
        confidence: 0.95,
    },
    MappingSeed {
        application_id: "macos-system-information",
        capability_id: "system.info",
        confidence: 0.95,
    },
    MappingSeed {
        application_id: "windows-system-information",
        capability_id: "system.info",
        confidence: 0.95,
    },
    MappingSeed {
        application_id: "linux-settings-about",
        capability_id: "system.info",
        confidence: 0.85,
    },
];

const EXAMPLES: &[ExampleSeed] = &[
    ExampleSeed {
        id: "example-screen-capture-en",
        capability_id: "screen.capture",
        text: "How can I take a screenshot?",
        language: "en",
    },
    ExampleSeed {
        id: "example-screen-capture-uk",
        capability_id: "screen.capture",
        text: "Як зробити знімок екрана?",
        language: "uk",
    },
    ExampleSeed {
        id: "example-screen-record-en",
        capability_id: "screen.record",
        text: "How can I record my screen?",
        language: "en",
    },
    ExampleSeed {
        id: "example-screen-record-uk",
        capability_id: "screen.record",
        text: "Як записати екран?",
        language: "uk",
    },
    ExampleSeed {
        id: "example-image-ocr-en",
        capability_id: "image.ocr",
        text: "How can I extract text from this image?",
        language: "en",
    },
    ExampleSeed {
        id: "example-image-ocr-uk",
        capability_id: "image.ocr",
        text: "Як витягнути текст із зображення?",
        language: "uk",
    },
    ExampleSeed {
        id: "example-image-resize-en",
        capability_id: "image.resize",
        text: "How can I resize this image?",
        language: "en",
    },
    ExampleSeed {
        id: "example-image-resize-uk",
        capability_id: "image.resize",
        text: "Як змінити розмір зображення?",
        language: "uk",
    },
    ExampleSeed {
        id: "example-image-convert-en",
        capability_id: "image.convert",
        text: "How can I convert this image to another format?",
        language: "en",
    },
    ExampleSeed {
        id: "example-image-convert-uk",
        capability_id: "image.convert",
        text: "Як конвертувати зображення в інший формат?",
        language: "uk",
    },
    ExampleSeed {
        id: "example-video-compress-en",
        capability_id: "video.compress",
        text: "How can I make this video smaller?",
        language: "en",
    },
    ExampleSeed {
        id: "example-video-compress-uk",
        capability_id: "video.compress",
        text: "Як зменшити розмір відео?",
        language: "uk",
    },
    ExampleSeed {
        id: "example-video-convert-en",
        capability_id: "video.convert",
        text: "How can I convert this video?",
        language: "en",
    },
    ExampleSeed {
        id: "example-video-convert-uk",
        capability_id: "video.convert",
        text: "Як конвертувати відео?",
        language: "uk",
    },
    ExampleSeed {
        id: "example-pdf-merge-en",
        capability_id: "pdf.merge",
        text: "How can I merge these PDFs?",
        language: "en",
    },
    ExampleSeed {
        id: "example-pdf-merge-uk",
        capability_id: "pdf.merge",
        text: "Як об'єднати PDF файли?",
        language: "uk",
    },
    ExampleSeed {
        id: "example-pdf-split-en",
        capability_id: "pdf.split",
        text: "How can I split this PDF?",
        language: "en",
    },
    ExampleSeed {
        id: "example-pdf-split-uk",
        capability_id: "pdf.split",
        text: "Як розділити PDF файл?",
        language: "uk",
    },
    ExampleSeed {
        id: "example-files-batch-rename-en",
        capability_id: "files.batch_rename",
        text: "How can I rename many files at once?",
        language: "en",
    },
    ExampleSeed {
        id: "example-files-batch-rename-uk",
        capability_id: "files.batch_rename",
        text: "Як перейменувати багато файлів одразу?",
        language: "uk",
    },
    ExampleSeed {
        id: "example-files-archive-en",
        capability_id: "files.archive",
        text: "How can I create or extract an archive?",
        language: "en",
    },
    ExampleSeed {
        id: "example-files-archive-uk",
        capability_id: "files.archive",
        text: "Як створити або розпакувати архів?",
        language: "uk",
    },
    ExampleSeed {
        id: "example-system-info-en",
        capability_id: "system.info",
        text: "How can I view system information?",
        language: "en",
    },
    ExampleSeed {
        id: "example-system-info-uk",
        capability_id: "system.info",
        text: "Як переглянути інформацію про систему?",
        language: "uk",
    },
];

const INSTRUCTIONS: &[InstructionSeed] = &[
    InstructionSeed {
        id: "instruction-macos-screenshot-screen-capture-en",
        application_id: "macos-screenshot",
        capability_id: "screen.capture",
        language: "en",
        content: "Open Screenshot.\nChoose a capture mode.\nSave the screenshot.",
    },
    InstructionSeed {
        id: "instruction-macos-screenshot-screen-record-en",
        application_id: "macos-screenshot",
        capability_id: "screen.record",
        language: "en",
        content: "Open Screenshot.\nChoose a recording mode.\nStart and stop the recording.",
    },
    InstructionSeed {
        id: "instruction-preview-pdf-merge-en",
        application_id: "macos-preview",
        capability_id: "pdf.merge",
        language: "en",
        content: "Open the PDFs in Preview.\nShow thumbnails.\nDrag pages together and save.",
    },
    InstructionSeed {
        id: "instruction-preview-pdf-split-en",
        application_id: "macos-preview",
        capability_id: "pdf.split",
        language: "en",
        content: "Open the PDF in Preview.\nShow thumbnails.\nDrag selected pages into a new document.",
    },
    InstructionSeed {
        id: "instruction-finder-files-archive-en",
        application_id: "macos-finder",
        capability_id: "files.archive",
        language: "en",
        content: "Select files in Finder.\nOpen the context menu.\nChoose Compress.",
    },
    InstructionSeed {
        id: "instruction-finder-files-batch-rename-en",
        application_id: "macos-finder",
        capability_id: "files.batch_rename",
        language: "en",
        content: "Select files in Finder.\nOpen the context menu.\nChoose Rename.",
    },
    InstructionSeed {
        id: "instruction-quicktime-screen-record-en",
        application_id: "macos-quicktime-player",
        capability_id: "screen.record",
        language: "en",
        content: "Open QuickTime Player.\nChoose New Screen Recording.\nSelect an area and start recording.",
    },
    InstructionSeed {
        id: "instruction-handbrake-video-compress-en",
        application_id: "handbrake",
        capability_id: "video.compress",
        language: "en",
        content: "Open the video in HandBrake.\nChoose a preset.\nStart Encode.",
    },
    InstructionSeed {
        id: "instruction-ffmpeg-video-convert-en",
        application_id: "ffmpeg",
        capability_id: "video.convert",
        language: "en",
        content: "Open a terminal.\nRun ffmpeg with input and output paths.\nCheck the converted file.",
    },
    InstructionSeed {
        id: "instruction-tesseract-image-ocr-en",
        application_id: "tesseract",
        capability_id: "image.ocr",
        language: "en",
        content: "Open a terminal.\nRun tesseract with the image path.\nRead the generated text file.",
    },
    InstructionSeed {
        id: "instruction-imagemagick-image-resize-en",
        application_id: "imagemagick",
        capability_id: "image.resize",
        language: "en",
        content: "Open a terminal.\nRun magick with resize options.\nSave the resized output.",
    },
    InstructionSeed {
        id: "instruction-pdf-arranger-pdf-merge-en",
        application_id: "pdf-arranger",
        capability_id: "pdf.merge",
        language: "en",
        content: "Open PDF Arranger.\nImport the PDF files.\nArrange pages and export.",
    },
];

pub fn seed_initial_data(repository: &Repository) -> DatabaseResult<SeedSummary> {
    for capability in CAPABILITIES {
        repository.upsert_capability(&CapabilityRecord {
            id: capability.id.to_string(),
            name: capability.name.to_string(),
            description: capability.description.to_string(),
        })?;
    }

    for application in APPLICATIONS {
        repository.upsert_application(&ApplicationRecord {
            id: application.id.to_string(),
            identifier: application.identifier.map(str::to_string),
            name: application.name.to_string(),
            platform: application.platform.to_string(),
            is_system: application.is_system,
            is_free: application.is_free,
            is_local: application.is_local,
        })?;
    }

    for mapping in MAPPINGS {
        repository.upsert_application_capability(&ApplicationCapabilityRecord {
            application_id: mapping.application_id.to_string(),
            capability_id: mapping.capability_id.to_string(),
            confidence: mapping.confidence,
        })?;
    }

    for example in EXAMPLES {
        repository.upsert_capability_example(&CapabilityExampleRecord {
            id: example.id.to_string(),
            capability_id: example.capability_id.to_string(),
            text: example.text.to_string(),
            language: example.language.to_string(),
        })?;
    }

    for instruction in INSTRUCTIONS {
        repository.upsert_application_instruction(&ApplicationInstructionRecord {
            id: instruction.id.to_string(),
            application_id: instruction.application_id.to_string(),
            capability_id: instruction.capability_id.to_string(),
            language: instruction.language.to_string(),
            content: instruction.content.to_string(),
        })?;
    }

    Ok(SeedSummary {
        application_capabilities_count: repository.count_application_capabilities()?,
        application_instructions_count: repository.count_application_instructions()?,
        application_metadata_count: repository.count_application_metadata()?,
        applications_count: repository.count_applications()?,
        capabilities_count: repository.count_capabilities()?,
        capability_evidence_count: repository.count_capability_evidence()?,
        capability_examples_count: repository.count_capability_examples()?,
        detected_applications_count: repository.count_detected_applications()?,
        documentation_sources_count: repository.count_documentation_sources()?,
        english_examples_count: repository.count_capability_examples_by_language("en")?,
        ukrainian_examples_count: repository.count_capability_examples_by_language("uk")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seed_is_idempotent_and_keeps_detected_applications_empty() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;

        let first_seed = seed_initial_data(&repository)?;
        let second_seed = seed_initial_data(&repository)?;

        assert_eq!(first_seed, second_seed);
        assert_eq!(first_seed.capabilities_count, 12);
        assert_eq!(first_seed.applications_count, 20);
        assert_eq!(first_seed.application_capabilities_count, 31);
        assert_eq!(first_seed.capability_examples_count, 24);
        assert_eq!(first_seed.application_instructions_count, 12);
        assert_eq!(first_seed.english_examples_count, 12);
        assert_eq!(first_seed.ukrainian_examples_count, 12);
        assert_eq!(first_seed.detected_applications_count, 0);
        assert_eq!(first_seed.application_metadata_count, 0);
        assert_eq!(first_seed.documentation_sources_count, 0);
        assert_eq!(first_seed.capability_evidence_count, 0);

        let applications = repository.list_applications()?;
        let preview = applications
            .iter()
            .find(|application| application.id == "macos-preview")
            .expect("macOS Preview should be seeded");

        assert_eq!(preview.identifier.as_deref(), Some("com.apple.Preview"));
        let preview_mappings =
            repository.list_application_capabilities_for_application("macos-preview")?;
        let preview_ocr_mapping = preview_mappings
            .iter()
            .find(|mapping| mapping.capability_id == "image.ocr")
            .expect("Preview should be mapped to OCR through the curated catalog");

        assert_eq!(preview_ocr_mapping.confidence, 0.85);

        Ok(())
    }

    #[test]
    fn video_compress_test_recommendations_are_database_backed() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;

        seed_initial_data(&repository)?;

        let recommendations =
            repository.find_test_recommendations("video.compress", Some("macos"), "en", 3)?;

        assert_eq!(recommendations.len(), 2);
        assert_eq!(recommendations[0].application.id, "handbrake");
        assert_eq!(recommendations[0].capability_id, "video.compress");
        assert!(recommendations[0].instruction_content.is_some());
        assert!(recommendations[0].confidence >= recommendations[1].confidence);

        Ok(())
    }
}
