#pragma once
#include "update_bootstrap_windows.hpp"
#include <utility>

namespace pressense::bootstrap {
// Same-instance issuer-owned byte transport. No external names or paths.
class Role6IssuerPipe final {
public:
    Role6IssuerPipe(Role6IssuerPipe&&) noexcept=default;
    Role6IssuerPipe(const Role6IssuerPipe&)=delete;
    static std::optional<Role6IssuerPipe> create_once(bool issuer_writes=true,bool child_reads_server=false) noexcept;
    HANDLE writer() const noexcept {return writer_.value;}
    HANDLE reader() const noexcept {return reader_.value;}
    Handle take_writer() noexcept {return std::move(writer_);}
    Handle take_reader() noexcept {return std::move(reader_);}
private:
    Role6IssuerPipe(Handle writer,Handle reader) noexcept : writer_(std::move(writer)),reader_(std::move(reader)) {}
    Handle writer_,reader_;
};
class Role6IssuerEnrollmentPipes final {
public:
    Role6IssuerEnrollmentPipes(Role6IssuerEnrollmentPipes&&) noexcept=default;
    Role6IssuerEnrollmentPipes(const Role6IssuerEnrollmentPipes&)=delete;
    static std::optional<Role6IssuerEnrollmentPipes> create_once() noexcept;
    HANDLE challenge_reader() const noexcept {return challenge_.reader();}
    HANDLE challenge_writer() const noexcept {return challenge_.writer();}
    HANDLE reply_writer() const noexcept {return reply_.writer();}
    Handle close_challenge_after_enrollment_once() noexcept {return challenge_.take_writer();}
    Handle take_reply_after_enrollment_once() noexcept {return reply_.take_reader();}
private:
    friend class IssuerParkedRole6Desktop;
    Role6IssuerEnrollmentPipes(Role6IssuerPipe challenge,Role6IssuerPipe reply) noexcept :
        challenge_(std::move(challenge)),reply_(std::move(reply)) {}
    Role6IssuerPipe challenge_,reply_;

};
}
